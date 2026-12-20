//! P2e differential and named settlement cases.

mod commits;
mod empty_frames;
mod isolation;
mod model;
mod random;
mod rules;
mod storage;

use self::model::{Model, Rows};
use crate::harness::descriptor;
use crate::persistent::{Directory, NO_TIME, compare_derived, compare_ledger};
use crate::reference_crate::Ledger;
use crate::support::{key, repo};
use deve_ledger::store::codec::{self, Outcome, RequestKey, Section};
use deve_ledger::store::{
    DeliveryBudget, Limits, Options, PageAnswer, RequestStatus, Settlement, Store,
};
use deve_ledger::{Response, decode_body_with_rules1_grammar, parse_frame};
use deve_model::request::RequestV1;
use deve_model::{BranchId, RepoId};
use std::collections::{BTreeMap, BTreeSet};

const REQUEST_TABLES: [&str; 4] = ["requests", "request_chunks", "rejected_seen", "claim_ops"];
const LEDGER_TABLES: [&str; 22] = [
    "heights",
    "history_order",
    "intents",
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "aliases",
    "docs",
    "waiting",
    "grants_by_grantee",
    "revocations_by_grant",
    "control_levels",
    "heads",
    "counters",
    "reach_L_op",
    "reach_R_op",
    "reach_L_node",
    "reach_R_node",
    "reach_L_chain",
    "reach_R_chain",
    "reach_L_revoke",
];

fn request_key(author: u8, number: u64) -> RequestKey {
    let mut request_id = [0; 16];
    request_id[8..].copy_from_slice(&number.to_be_bytes());
    RequestKey {
        creating_key: key(if author == 0 { "D1" } else { "D2" }),
        request_id,
    }
}

fn request_key_bytes(key: RequestKey) -> [u8; 48] {
    [key.creating_key.0.as_slice(), &key.request_id]
        .concat()
        .try_into()
        .unwrap()
}

fn digest_entry(repo: RepoId, frames: &[&[u8]]) -> [u8; 32] {
    // The store's invalid empty-entry call still takes an opaque digest.
    if frames.is_empty() {
        return [0; 32];
    }
    RequestV1::signed_entry(repo, frames).unwrap().digest()
}

fn encode_entry(repo: RepoId, frames: &[&[u8]], emit: impl FnMut(&[u8])) {
    RequestV1::signed_entry(repo, frames).unwrap().emit(emit);
}

fn ledger_tables(store: &Store) -> Vec<Rows> {
    LEDGER_TABLES
        .into_iter()
        .chain(["delivery"])
        .map(|name| store.table_rows(name).unwrap())
        .collect()
}

fn request_tables(store: &Store) -> [Rows; 4] {
    REQUEST_TABLES.map(|name| store.table_rows(name).unwrap())
}

struct Check {
    store: Option<Store>,
    dir: Directory,
    options: Options<'static>,
    model: Model,
    lookups: BTreeMap<[u8; 48], (RequestKey, BTreeSet<[u8; 32]>)>,
    branches: BTreeSet<BranchId>,
}

impl Check {
    fn new() -> Self {
        Self::with_options(Limits::default(), DeliveryBudget::default().row_bytes)
    }

    fn with_options(limits: Limits, row_bytes: usize) -> Self {
        let dir = Directory::new();
        let delivery = DeliveryBudget {
            row_bytes,
            total_bytes: u64::MAX,
            max_age_ms: None,
        };
        let options = Options {
            limits,
            delivery,
            replica_budget: super::REPLICA_BUDGET,
            ..Options::default()
        };
        let pin = repo("R1");
        let store = Store::create(&dir.0, &descriptor(), pin, options, NO_TIME).unwrap();
        let mut ledger = Ledger::new(pin, &descriptor(), &[1]).unwrap();
        if limits != Limits::default() {
            assert_eq!(limits, Limits::uniform(limits.events));
            ledger.set_capacity_limit(limits.events as usize);
        }
        let model = Model::new(ledger, &store, delivery);
        Self {
            store: Some(store),
            dir,
            options,
            model,
            lookups: BTreeMap::new(),
            branches: BTreeSet::from([BranchId::MAIN]),
        }
    }

    fn store(&self) -> &Store {
        self.store.as_ref().unwrap()
    }

    fn store_mut(&mut self) -> &mut Store {
        self.store.as_mut().unwrap()
    }

    fn collect_branches(&mut self, frames: &[&[u8]]) {
        for frame in frames {
            if let Ok(parsed) = parse_frame(frame)
                && let Ok(decoded) = decode_body_with_rules1_grammar(parsed.body)
            {
                self.branches.insert(decoded.op.branch);
            }
        }
    }

    fn batch_live(&mut self, frames: &[&[u8]], time: Option<u64>) -> Vec<Response> {
        self.collect_branches(frames);
        let requests_before = request_tables(self.store());
        let aliases_before = self.store().table_rows("aliases").unwrap();
        let expected = self.model.batch(frames, time);
        let got = if let [frame] = frames {
            vec![self.store_mut().deliver(frame, &|| time).unwrap()]
        } else {
            self.store_mut().deliver_batch(frames, &|| time).unwrap()
        };
        assert_eq!(expected, got);
        assert_eq!(requests_before, request_tables(self.store()));
        assert_eq!(aliases_before, self.store().table_rows("aliases").unwrap());
        self.compare();
        got
    }

    fn batch(&mut self, frames: &[&[u8]], time: Option<u64>) -> Vec<Response> {
        let answer = self.batch_live(frames, time);
        self.reopen();
        answer
    }

    fn settle_at(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        frames: &[&[u8]],
        time: Option<u64>,
    ) -> Settlement {
        let expected = self.settle_live(key, repo, frames, time);
        self.reopen();
        expected
    }

    fn settle(&mut self, key: RequestKey, frames: &[&[u8]]) -> Settlement {
        self.settle_at(key, repo("R1"), frames, None)
    }

    fn settle_live(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        frames: &[&[u8]],
        time: Option<u64>,
    ) -> Settlement {
        self.collect_branches(frames);
        let digest = digest_entry(repo, frames);
        self.lookups
            .entry(request_key_bytes(key))
            .or_insert_with(|| (key, BTreeSet::new()))
            .1
            .insert(digest);
        let before = ledger_tables(self.store());
        let was_terminal = self
            .model
            .records
            .get(&request_key_bytes(key))
            .is_some_and(|record| !matches!(record.outcome, Outcome::Waiting { .. }));
        let expected = self.model.settle(key, repo, frames, time);
        let got = self
            .store_mut()
            .settle_signed_entry(key, repo, digest, frames, &|| time)
            .unwrap();
        assert_eq!(got, expected);
        let newly_committed = matches!(&got, Settlement::Receipt(r) if r.state == deve_ledger::store::ReceiptState::Committed)
            && !was_terminal;
        if !newly_committed {
            assert_eq!(
                before,
                ledger_tables(self.store()),
                "settlement changed ledger tables"
            );
        }
        self.compare();
        got
    }

    fn close(&mut self) {
        self.store.take().unwrap().close().unwrap();
    }

    fn open(&mut self) {
        self.store = Some(Store::open(&self.dir.0, repo("R1"), self.options, NO_TIME).unwrap());
    }

    fn reopen(&mut self) {
        self.close();
        self.open();
        self.compare();
    }

    fn rebuild(&mut self) {
        self.store_mut().rebuild_derived().unwrap();
        self.model.delivery.rebuilt(self.store.as_ref().unwrap());
        self.compare();
        self.reopen();
    }

    fn compare(&self) {
        let store = self.store();
        store.test_check_hot().unwrap();
        compare_ledger(
            store,
            &self.model.ledger,
            &self.branches,
            &self.model.received,
        );
        compare_derived(store, &self.model.ledger);
        assert_eq!(request_tables(store), self.model.request_rows());
        self.model.delivery.compare(store);
        for (raw_key, (key, digests)) in &self.lookups {
            let record = self.model.records.get(raw_key);
            for digest in digests.iter().copied().chain([[0; 32]]) {
                let expected = match record {
                    None => RequestStatus::Unknown,
                    Some(record) if digest != record.digest => RequestStatus::RequestConflict,
                    Some(record) if matches!(record.outcome, Outcome::Waiting { .. }) => {
                        RequestStatus::Waiting
                    }
                    Some(record) => {
                        RequestStatus::Receipt(model::receipt(store.repo(), *key, record))
                    }
                };
                assert_eq!(store.request_status(*key, digest).unwrap(), expected);
            }
            if let Some(record) = record {
                let encoded = codec::encode(record).unwrap();
                if let Some(fp) = encoded.fingerprint {
                    let mut changed = fp;
                    changed[0] ^= 1;
                    for p in encoded.pages {
                        assert_eq!(
                            store
                                .request_page(*key, record.digest, fp, p.section, p.number)
                                .unwrap(),
                            PageAnswer::Page(p.value[1..].to_vec())
                        );
                        assert_eq!(
                            store
                                .request_page(*key, record.digest, changed, p.section, p.number)
                                .unwrap(),
                            PageAnswer::ReceiptChanged
                        );
                    }
                    assert_eq!(
                        store
                            .request_page(*key, record.digest, fp, Section::Claim, 0)
                            .unwrap(),
                        PageAnswer::NoSuchPage
                    );
                }
            }
        }
        for author in 0..2 {
            assert_eq!(
                store
                    .request_status(request_key(author, u64::MAX), [0; 32])
                    .unwrap(),
                RequestStatus::Unknown
            );
        }
    }
}
