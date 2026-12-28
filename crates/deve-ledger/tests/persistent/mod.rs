//! Compare the persistent store to a reference driven by the same frames.
#![allow(dead_code)]

use deve_ledger::store::{DeliveryBudget, Limits, Options, Store, StoreError};
use deve_ledger::{Descriptor, LedgerError, Response, State};
use deve_model::{BranchId, NodeId, OpId, Payload, RepoId, Target};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::ops::Deref;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};

#[cfg(test)]
use super::reference_crate::Ledger as Reference;

pub const NO_TIME: &dyn Fn() -> Option<u64> = &|| None;
static NEXT_DIR: AtomicUsize = AtomicUsize::new(0);

// Recompute from the plain ledger on each offer, independent of the
// store's delta accounting and its resident revocation index.
pub fn peer_offer(
    reference: &mut Reference,
    frame: &[u8],
    cap: deve_ledger::store::Pending,
) -> Option<Response> {
    let mut trial = reference.clone();
    let outcome = trial.deliver(frame);
    if matches!(outcome,Response::New(s) if s!=State::Admitted) {
        let mut rows = 0;
        let mut bytes = 0;
        for (id, state) in trial.ops() {
            if state != State::Admitted {
                rows += 1;
                bytes += trial.kept_body(&id).unwrap().len() as u64 + 68;
            }
        }
        if rows > cap.rows || bytes > cap.bytes {
            return None;
        }
    }
    *reference = trial;
    Some(outcome)
}

// Read the primary records independently of the pool and its index.
fn scan_rights(store: &Store) -> (BTreeSet<OpId>, BTreeMap<OpId, Vec<OpId>>) {
    let mut admitted = BTreeSet::new();
    let mut waiting = BTreeMap::<OpId, Vec<OpId>>::new();
    let cut = store.test_read().unwrap();
    let ops = cut.ops().unwrap();
    for &(id, state) in &ops {
        let op = cut.op(&id).unwrap().unwrap();
        if op.signer != store.root_key() {
            continue;
        }
        match op.payload {
            Payload::Grant(_) | Payload::Revocation(_) if state == State::Admitted => {
                admitted.insert(id);
            }
            Payload::Revocation(r) if state.is_pending() => {
                waiting.entry(r.grant).or_default().push(id);
            }
            _ => {}
        }
    }
    for grant in ops.iter().map(|&(id, _)| id).chain(waiting.keys().copied()) {
        assert_eq!(
            store.waiting_revocations(grant).unwrap(),
            Some(waiting.get(&grant).cloned().unwrap_or_default())
        );
    }
    (admitted, waiting)
}

pub struct Directory(pub PathBuf);

impl Directory {
    pub fn new() -> Self {
        loop {
            let path = std::env::temp_dir().join(format!(
                "deve-ledger-store-{}-{}",
                std::process::id(),
                NEXT_DIR.fetch_add(1, Ordering::Relaxed)
            ));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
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

pub struct Pair<const REPLICA_BUDGET: u64 = 0> {
    store: Option<Store>,
    pub directory: Directory,
    reference: Reference,
    received: BTreeMap<OpId, Option<u64>>,
    descriptor: Descriptor,
    supported: Vec<u16>,
    simulated: Vec<u16>,
    active_limit: Limits,
    configured: Limits,
    branches: BTreeSet<BranchId>,
    commit_number: u64,
    prefix: Option<[u8; 32]>,
}

impl<const REPLICA_BUDGET: u64> Pair<REPLICA_BUDGET> {
    pub fn new(
        pin: RepoId,
        descriptor: &Descriptor,
        supported: &[u16],
    ) -> Result<Self, LedgerError> {
        let directory = Directory::new();
        let reference = match Reference::new(pin, descriptor, supported) {
            Ok(ledger) => ledger,
            Err(error) => {
                let outcome = Store::create(
                    &directory.0,
                    descriptor,
                    pin,
                    Options {
                        supported,
                        ..Options::default()
                    },
                    NO_TIME,
                );
                match (error, outcome.err()) {
                    (LedgerError::NoDecoder(v), Some(StoreError::NoDecoder(w))) => assert_eq!(v, w),
                    (other, Some(StoreError::Descriptor(actual))) => assert_eq!(other, actual),
                    (want, got) => panic!("constructor refused differently: {want:?}, {got:?}"),
                }
                return Err(error);
            }
        };
        Ok(Self {
            store: None,
            directory,
            reference,
            received: BTreeMap::new(),
            descriptor: *descriptor,
            supported: supported.to_vec(),
            simulated: Vec::new(),
            active_limit: Limits::default(),
            configured: Limits::default(),
            branches: [BranchId::MAIN].into_iter().collect(),
            commit_number: 0,
            prefix: None,
        })
    }

    fn options(&self) -> Options<'_> {
        Options {
            supported: &self.supported,
            replica_budget: REPLICA_BUDGET,
            simulated: &self.simulated,
            limits: self.active_limit,
            delivery: DeliveryBudget {
                row_bytes: 16 * 1024 * 1024,
                total_bytes: u64::MAX,
                max_age_ms: None,
            },
            ..Options::default()
        }
    }

    fn ensure_store(&mut self) {
        if self.store.is_none() {
            self.active_limit = self.configured;
            self.store = Some(
                Store::create(
                    &self.directory.0,
                    &self.descriptor,
                    self.repo(),
                    self.options(),
                    NO_TIME,
                )
                .unwrap(),
            );
        }
    }

    pub fn store(&self) -> &Store {
        self.store.as_ref().unwrap()
    }

    pub fn deliver(&mut self, frame: &[u8]) -> Response {
        self.batch(&[frame])[0]
    }

    pub fn batch(&mut self, frames: &[&[u8]]) -> Vec<Response> {
        self.ensure_store();
        for frame in frames {
            if let Ok(parsed) = deve_ledger::parse_frame(frame)
                && let Ok(decoded) = deve_ledger::decode_body_with_rules1_grammar(parsed.body)
            {
                self.branches.insert(decoded.op.branch);
            }
        }
        let before = self.commit_input();
        let expected: Vec<_> = frames.iter().map(|f| self.reference.deliver(f)).collect();
        let store = self.store.as_mut().unwrap();
        let got = if let [frame] = frames {
            vec![store.deliver(frame, NO_TIME).unwrap()]
        } else {
            store.deliver_batch(frames, NO_TIME).unwrap()
        };
        assert_eq!(got, expected);
        self.check_step(before, true);
        got
    }

    pub fn peer(
        &mut self,
        inputs: &[deve_ledger::store::PeerFrame<'_>],
        cap: deve_ledger::store::Pending,
        limit: usize,
        reopen: bool,
    ) -> usize {
        use deve_ledger::store::DeliverySliceLimits;
        self.ensure_store();
        let before = self.commit_input();
        let rights = scan_rights(self.store());
        let signals = std::sync::Arc::new(AtomicUsize::new(0));
        let count = signals.clone();
        self.store.as_mut().unwrap().watch_rights(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        let result = self
            .store
            .as_mut()
            .unwrap()
            .deliver_peer_slice(
                inputs,
                cap,
                DeliverySliceLimits {
                    frames: limit,
                    time: std::time::Duration::MAX,
                    ..Default::default()
                },
                NO_TIME,
            )
            .unwrap();
        assert!((1..=limit.min(inputs.len())).contains(&result.consumed));
        assert_eq!(result.slots.len(), result.consumed);
        for (input, slot) in inputs.iter().zip(result.slots) {
            let frame = input.wire;
            assert_eq!(slot, peer_offer(&mut self.reference, frame, cap));
            if matches!(slot, Some(Response::New(_)))
                && let Ok(parsed) = deve_ledger::parse_frame(frame)
                && let Ok(decoded) = deve_ledger::decode_body_with_rules1_grammar(parsed.body)
            {
                self.branches.insert(decoded.op.branch);
                self.received.insert(decoded.id, input.received);
            }
        }
        let ids = &self.admissions()[before.0..];
        assert_eq!(result.commit.is_some(), !ids.is_empty());
        assert_eq!(
            result
                .commit
                .iter()
                .flat_map(|c| c.admissions.iter().map(|a| a.id))
                .collect::<Vec<_>>(),
            ids.iter().map(|(_, id)| *id).collect::<Vec<_>>()
        );
        self.compare_derived();
        let after = scan_rights(self.store());
        assert_eq!(signals.load(Ordering::SeqCst), usize::from(rights != after));
        self.check_step(before, reopen);
        if reopen {
            assert_eq!(scan_rights(self.store()), after);
            self.compare_derived();
        }
        result.consumed
    }

    pub fn set_capacity_limit(&mut self, first_illegal: usize) {
        self.configured = Limits::uniform(first_illegal as u64);
        self.reference.set_capacity_limit(first_illegal);
    }

    pub fn raise_limits(&mut self) {
        self.ensure_store();
        let before = self.commit_input();
        self.reference.raise_limits();
        self.active_limit = self.configured;
        self.reopen();
        self.check_step(before, true);
    }

    pub fn upgrade(&mut self, versions: &[u16]) -> Result<(), LedgerError> {
        self.ensure_store();
        let result = self.reference.upgrade(versions);
        if let Err(LedgerError::NoDecoder(expected)) = result {
            self.store.take().unwrap().close().unwrap();
            assert!(matches!(
                Store::open(&self.directory.0, self.repo(), Options { supported: versions, ..self.options() }, NO_TIME),
                Err(StoreError::NoDecoder(actual)) if actual == expected
            ));
        } else {
            self.supported.extend_from_slice(versions);
        }
        self.reopen();
        self.compare();
        result
    }

    pub fn upgrade_simulated(&mut self, versions: &[u16]) -> Result<(), LedgerError> {
        let result = self.reference.upgrade_simulated(versions);
        if result.is_ok() {
            self.simulated.extend_from_slice(versions);
        }
        if self.store.is_some() {
            if result == Err(LedgerError::NoDecoder(0)) {
                self.store.take().unwrap().close().unwrap();
                assert!(matches!(
                    Store::open(
                        &self.directory.0,
                        self.repo(),
                        Options {
                            simulated: versions,
                            ..self.options()
                        },
                        NO_TIME
                    ),
                    Err(StoreError::NoDecoder(0))
                ));
            }
            self.reopen();
            self.compare();
        }
        result
    }

    fn reopen(&mut self) {
        if let Some(store) = self.store.take() {
            store.close().unwrap();
        }
        self.store =
            Some(Store::open(&self.directory.0, self.repo(), self.options(), NO_TIME).unwrap());
    }

    fn commit_input(&self) -> (usize, Heads) {
        (self.admissions().len(), heads(&self.reference))
    }

    fn check_step(&mut self, (previous, heads): (usize, Heads), reopen: bool) {
        let ids = &self.admissions()[previous..];
        let mut expected = None;
        if !ids.is_empty() {
            let n = self.commit_number + 1;
            let prev = self.prefix.unwrap_or_else(|| {
                let generation = table_value(self.store(), "counters", b"generation");
                Sha256::new()
                    .chain_update(b"deve-notebook.delivery\0")
                    .chain_update(&generation[1..])
                    .finalize()
                    .into()
            });
            let hash = fingerprint(prev, n, ids.iter().map(|(_, id)| *id));
            let touched = ids
                .iter()
                .filter_map(|&(target, id)| {
                    let op = self.op(&id).unwrap();
                    (target != Target::Repository).then_some(dag_branch(target, op.branch))
                })
                .collect::<BTreeSet<_>>();
            let row = delivery_value(hash, None, ids.iter().map(|(_, id)| *id), &heads, &touched);
            expected = Some((n, row));
            self.commit_number = n;
            self.prefix = Some(hash);
        }
        self.compare_commit(&expected);
        self.compare();
        if reopen {
            self.reopen();
            self.compare_commit(&expected);
            self.compare();
        }
    }

    fn compare_commit(&self, expected: &Option<(u64, Vec<u8>)>) {
        let next = table_value(self.store(), "counters", b"next_commit");
        assert_eq!(
            next,
            [&[1][..], &(self.commit_number + 1).to_be_bytes()].concat()
        );
        if let Some((n, value)) = expected {
            assert_eq!(
                table_value(self.store(), "delivery", &n.to_be_bytes()),
                *value,
                "delivery {n}"
            );
        }
    }

    pub fn compare(&self) {
        self.store().test_check_hot().unwrap();
        compare_ledger(
            self.store(),
            &self.reference,
            &self.branches,
            &self.received,
        );
    }

    pub fn rebuild(&mut self) {
        self.compare_derived();
        let old = table_value(self.store(), "counters", b"generation");
        self.store.as_mut().unwrap().rebuild_derived().unwrap();
        self.commit_number = 0;
        self.prefix = None;
        let generation = table_value(self.store(), "counters", b"generation");
        assert_ne!(generation, old);
        assert!(self.store().table_rows("delivery").unwrap().is_empty());
        assert_eq!(
            table_value(self.store(), "counters", b"next_commit"),
            versioned(&1u64.to_be_bytes())
        );
        assert_eq!(
            table_value(self.store(), "counters", b"evicted_through"),
            versioned(&0u64.to_be_bytes())
        );
        let initial = Sha256::new()
            .chain_update(b"deve-notebook.delivery\0")
            .chain_update(&generation[1..])
            .finalize();
        assert_eq!(
            table_value(self.store(), "counters", b"fp_evicted"),
            versioned(&initial)
        );
        self.compare_derived();
        self.reopen();
        self.compare();
        self.compare_derived();
    }

    pub fn compare_derived(&self) {
        compare_derived(self.store(), &self.reference);
    }
}

pub fn compare_ledger(
    persistent: &Store,
    reference: &Reference,
    branches: &BTreeSet<BranchId>,
    received: &BTreeMap<OpId, Option<u64>>,
) {
    assert_eq!(persistent.repo(), reference.repo());
    assert_eq!(persistent.root_key(), reference.root_key());
    assert_eq!(
        persistent.supported_versions(),
        reference.supported_versions()
    );
    let store = persistent.test_read().unwrap();
    assert_eq!(store.snapshot().unwrap(), reference.snapshot());
    let mut all: Vec<_> = reference.ops().collect();
    all.sort_unstable_by_key(|(id, _)| *id);
    assert_eq!(store.ops().unwrap(), all);

    let mut keys = BTreeMap::new();
    let mut seqs = BTreeMap::new();
    let mut log = BTreeMap::new();
    for &(target, id) in reference.admissions() {
        let dag = dag_bytes(target);
        let seq = seqs.entry(dag).or_insert(0u64);
        let mut key = dag.to_vec();
        key.extend_from_slice(&seq.to_be_bytes());
        let body = reference.kept_body(&id).unwrap();
        let sig = reference.kept_signature(&id).unwrap();
        let frame = deve_ledger::encode_frame(body, sig);
        log.insert(key, versioned(&frame));
        keys.insert(id, *seq);
        *seq += 1;
    }
    assert_eq!(
        store.table_rows("dag_log").unwrap(),
        log.into_iter().collect::<Vec<_>>()
    );
    let mut pending = Vec::new();
    let op_rows = store.table_rows("ops").unwrap();
    assert_eq!(op_rows.len(), all.len());
    let mut docs = BTreeSet::new();
    for ((id, state), (key, value)) in all.into_iter().zip(op_rows) {
        assert_eq!(key, id.0);
        let op = reference.op(&id).unwrap();
        let body = reference.kept_body(&id).unwrap();
        let sig = reference.kept_signature(&id).unwrap();
        assert_eq!(store.state(&id).unwrap(), Some(state));
        assert_eq!(store.kept_signature(&id).unwrap(), Some(*sig));
        assert_eq!(store.kept_body(&id).unwrap().as_deref(), Some(body));
        assert_eq!(store.op(&id).unwrap().as_ref(), Some(op));
        assert_eq!(
            store.control_level(&id).unwrap(),
            reference.control_level(&id)
        );
        for &branch in branches {
            assert_eq!(
                store.is_visible(&id, branch).unwrap(),
                reference.is_visible(&id, branch)
            );
        }
        if let Target::Doc(doc) = op.target {
            docs.insert(doc);
        }
        if let Payload::Move(_) = op.payload {
            let node = NodeId(id.0);
            let kind = reference.node_kind(&node);
            assert_eq!(store.node_kind(&node).unwrap(), kind);
            if kind == Some(deve_model::NodeKind::Doc) {
                docs.insert(node);
            }
        }
        if let Payload::Grant(_) = op.payload {
            let mut revocations = reference.revocations_of(&id);
            revocations.sort_unstable();
            assert_eq!(store.revocations_of(&id).unwrap(), revocations);
        }
        let expected = op_row(
            op,
            state,
            keys.get(&id).copied(),
            received.get(&id).copied().flatten(),
        );
        assert_eq!(value, expected, "OpRecord for {id:?}");
        if state != State::Admitted {
            pending.push((
                id.0.to_vec(),
                versioned(&deve_ledger::encode_frame(body, sig)),
            ));
        }
    }
    assert_eq!(store.table_rows("pending_frames").unwrap(), pending);
    assert_eq!(
        persistent.pending_usage().unwrap(),
        deve_ledger::store::Pending {
            rows: pending.len() as u64,
            bytes: pending.iter().map(|(_, v)| v.len() as u64 - 1).sum()
        }
    );
    for doc in docs {
        assert_eq!(persistent.is_held(&doc).unwrap(), reference.is_held(&doc));
        assert_eq!(store.text(&doc).unwrap(), reference.text(&doc));
    }
}

pub fn compare_derived(persistent: &Store, reference: &Reference) {
    type Expected = std::collections::BTreeMap<Vec<u8>, Vec<u8>>;
    let mut grants = Expected::new();
    let mut revocations = Expected::new();
    let mut levels = Expected::new();
    let mut waiting = Expected::new();
    let mut docs = BTreeMap::new();
    for (id, state) in reference.ops() {
        let op = reference.op(&id).unwrap();
        if let Target::Doc(d) = op.target {
            let total = docs.entry(d).or_insert(0u64);
            *total += u64::from(state == State::Admitted);
        }
        if state == State::Admitted
            && let Payload::Grant(g) = &op.payload
        {
            grants.insert([g.grantee.0, id.0].concat(), vec![]);
            for rv in reference.revocations_of(&id) {
                revocations.insert([id.0, rv.0].concat(), vec![]);
            }
        }
        if let Some((level, author)) = reference.control_level(&id) {
            let mut value = versioned(&author.0);
            value.push(if level == deve_ledger::Level::UndoOwn {
                1
            } else {
                2
            });
            levels.insert(id.0.to_vec(), value);
        }
        if state.is_pending() {
            for d in op.parents.iter().chain(op.auth_deps.iter()) {
                if reference.state(d) != Some(State::Admitted) {
                    waiting.insert([d.0, id.0].concat(), vec![]);
                }
            }
        }
    }
    let doc_rows: Expected = docs
        .into_iter()
        .filter_map(|(d, total)| {
            let held = reference.is_held(&d);
            let mut value = versioned(&total.to_be_bytes());
            value.push(u8::from(held));
            (total > 0 || held).then_some((d.0.to_vec(), value))
        })
        .collect();
    let heads = heads(reference)
        .into_iter()
        .flat_map(|(key, ids)| {
            ids.into_iter()
                .map(move |id| ([key.as_slice(), id.0.as_slice()].concat(), vec![]))
        })
        .collect();
    // P5-2's admission tables (S1 §4), derived from the reference alone:
    // h(o) = 0 with no dependencies, else 1 + max h(d) over parents and auth_deps.
    // Heights are computed in the reference's admission order, which is
    // causal, so every dependency's height is known before its dependant's.
    let mut height = BTreeMap::<OpId, u64>::new();
    for &(_, id) in reference.admissions() {
        let op = reference.op(&id).unwrap();
        let h = op
            .parents
            .iter()
            .chain(op.auth_deps.iter())
            .map(|d| {
                let dependency = height
                    .get(d)
                    .unwrap_or_else(|| panic!("{id:?} admitted before its dependency {d:?}"));
                dependency + 1
            })
            .max()
            .unwrap_or(0);
        assert!(height.insert(id, h).is_none(), "{id:?} admitted twice");
    }
    let mut heights_rows = Expected::new();
    let mut history_rows = Expected::new();
    let mut intent_rows = Expected::new();
    for (id, state) in reference.ops() {
        if state != State::Admitted {
            continue;
        }
        let op = reference.op(&id).unwrap();
        let h = height[&id];
        let dag = dag_bytes(op.target);
        heights_rows.insert(id.0.to_vec(), versioned(&h.to_be_bytes()));
        history_rows.insert([dag.as_slice(), &h.to_be_bytes(), &id.0].concat(), vec![]);
        intent_rows.insert(
            [op.author.0.as_slice(), &op.intent.0, &dag, &id.0].concat(),
            vec![],
        );
    }
    for (table, want) in [
        ("heights", heights_rows),
        ("history_order", history_rows),
        ("intents", intent_rows),
        ("docs", doc_rows),
        ("waiting", waiting),
        ("grants_by_grantee", grants),
        ("revocations_by_grant", revocations),
        ("control_levels", levels),
        ("heads", heads),
    ] {
        assert_eq!(
            persistent.table_rows(table).unwrap(),
            want.into_iter().collect::<Vec<_>>(),
            "{table}"
        );
    }
}

// Reference-facing diagnostics and arrival order stay available to the
// existing assertions. The actual store observes the mapped queries above.
impl<const REPLICA_BUDGET: u64> Deref for Pair<REPLICA_BUDGET> {
    type Target = Reference;
    fn deref(&self) -> &Reference {
        &self.reference
    }
}

type Heads = BTreeMap<[u8; 49], BTreeSet<OpId>>;

pub fn heads(reference: &Reference) -> Heads {
    let mut result: Heads = BTreeMap::new();
    for (id, state) in reference.ops() {
        if state != State::Admitted {
            continue;
        }
        let op = reference.op(&id).unwrap();
        if op.target != Target::Repository {
            result
                .entry(dag_branch(op.target, op.branch))
                .or_default()
                .insert(id);
        }
    }
    for (id, state) in reference.ops() {
        if state != State::Admitted {
            continue;
        }
        let op = reference.op(&id).unwrap();
        if let Some(group) = result.get_mut(&dag_branch(op.target, op.branch)) {
            for parent in op.parents.iter() {
                group.remove(parent);
            }
        }
    }
    result
}

fn dag_bytes(target: Target) -> [u8; 33] {
    let mut bytes = [0; 33];
    if let Target::Doc(doc) = target {
        bytes[0] = 2;
        bytes[1..].copy_from_slice(&doc.0);
    } else {
        bytes[0] = u8::from(target == Target::Tree);
    }
    bytes
}

pub fn dag_branch(target: Target, branch: BranchId) -> [u8; 49] {
    [dag_bytes(target).as_slice(), branch.0.as_slice()]
        .concat()
        .try_into()
        .unwrap()
}

pub fn fingerprint(prev: [u8; 32], n: u64, ids: impl ExactSizeIterator<Item = OpId>) -> [u8; 32] {
    let mut hash = Sha256::new()
        .chain_update(b"deve-notebook.delivery\0")
        .chain_update(prev)
        .chain_update(n.to_be_bytes())
        .chain_update((ids.len() as u64).to_be_bytes());
    for id in ids {
        hash.update(id.0);
    }
    hash.finalize().into()
}

pub fn delivery_value(
    hash: [u8; 32],
    time: Option<u64>,
    ids: impl ExactSizeIterator<Item = OpId>,
    before: &Heads,
    touched: &BTreeSet<[u8; 49]>,
) -> Vec<u8> {
    let mut row = vec![1, 1];
    row.extend_from_slice(&hash);
    row.push(u8::from(time.is_some()));
    if let Some(time) = time {
        row.extend_from_slice(&time.to_be_bytes());
    }
    row.extend_from_slice(&(ids.len() as u32).to_be_bytes());
    for id in ids {
        row.extend_from_slice(&id.0);
    }
    row.extend_from_slice(&(touched.len() as u32).to_be_bytes());
    for group in touched {
        row.extend_from_slice(group);
        row.extend_from_slice(&(before.get(group).map_or(0, BTreeSet::len) as u32).to_be_bytes());
        for id in before.get(group).into_iter().flatten() {
            row.extend_from_slice(&id.0);
        }
    }
    row
}

pub fn table_value(store: &Store, table: &str, key: &[u8]) -> Vec<u8> {
    store
        .table_rows(table)
        .unwrap()
        .into_iter()
        .find(|(k, _)| k == key)
        .unwrap()
        .1
}

pub fn versioned(bytes: &[u8]) -> Vec<u8> {
    [&[1][..], bytes].concat()
}

fn op_row(op: &deve_model::Op, state: State, seq: Option<u64>, received: Option<u64>) -> Vec<u8> {
    use deve_model::{NodeKind, NodeRef};
    let (kind, creates) = match &op.payload {
        Payload::Insert { .. } => (1, 0),
        Payload::Delete { .. } => (2, 0),
        Payload::Move(m) => (
            3,
            match m.child {
                NodeRef::New(NodeKind::Dir) => 1,
                NodeRef::New(NodeKind::Doc) => 2,
                NodeRef::Existing(_) => 0,
            },
        ),
        Payload::Undo { .. } => (4, 0),
        Payload::Revert { .. } => (5, 0),
        Payload::Anchor(_) => (16, 0),
        Payload::Grant(_) => (17, 0),
        Payload::Revocation(_) => (18, 0),
    };
    let state_tag = match state {
        State::Admitted => 0,
        State::Parked => 1,
        State::Held(_) => 2,
        State::Rejected(_) => 3,
    };
    let reason = if state_tag >= 2 { state.reason() } else { None };
    let mut value = vec![1, state_tag, u8::from(reason.is_some())];
    if let Some(reason) = reason {
        value.extend_from_slice(&(reason.len() as u32).to_be_bytes());
        value.extend_from_slice(reason.as_bytes());
    }
    value.extend_from_slice(&op.rules.to_be_bytes());
    value.extend_from_slice(&[kind, creates]);
    value.extend_from_slice(&dag_branch(op.target, op.branch));
    value.push(u8::from(seq.is_some()));
    if let Some(seq) = seq {
        value.extend_from_slice(&seq.to_be_bytes());
    }
    value.push(u8::from(received.is_some()));
    if let Some(time) = received {
        value.extend_from_slice(&time.to_be_bytes());
    }
    value
}
