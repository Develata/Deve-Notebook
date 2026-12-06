//! Independent request model over the in-memory reference ledger.

use super::{digest_entry, request_key_bytes};
use crate::persistent::{dag_branch, delivery_value, fingerprint, heads, table_value, versioned};
use crate::reference_crate::Ledger;
use deve_ledger::store::codec::*;
use deve_ledger::store::{DeliveryBudget, Receipt, ReceiptState, Settlement, Store};
use deve_ledger::{Response, State, op_id, parse_frame};
use deve_model::{OpId, RepoId, Target};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

type KeyBytes = [u8; 48];
pub type Rows = Vec<(Vec<u8>, Vec<u8>)>;

pub struct Model {
    pub ledger: Ledger,
    pub received: BTreeMap<OpId, Option<u64>>,
    pub records: BTreeMap<KeyBytes, RequestRecord>,
    pub rejected: BTreeMap<Vec<u8>, Vec<u8>>,
    pub delivery: Delivery,
}

impl Model {
    pub fn new(ledger: Ledger, store: &Store, budget: DeliveryBudget) -> Self {
        Self {
            ledger,
            received: BTreeMap::new(),
            records: BTreeMap::new(),
            rejected: BTreeMap::new(),
            delivery: Delivery::new(store, budget),
        }
    }

    pub fn batch(&mut self, frames: &[&[u8]], time: Option<u64>) -> Vec<Response> {
        let before = self.ledger.clone();
        let replies = frames
            .iter()
            .map(|frame| self.ledger.deliver(frame))
            .collect();
        self.record_op_times(time);
        self.delivery.advance(&before, &self.ledger, time);
        replies
    }

    fn record_op_times(&mut self, time: Option<u64>) {
        for (id, _) in self.ledger.ops() {
            self.received.entry(id).or_insert(time);
        }
    }

    pub fn settle(
        &mut self,
        key: RequestKey,
        repo: RepoId,
        frames: &[&[u8]],
        time: Option<u64>,
    ) -> Settlement {
        if repo != self.ledger.repo() {
            return Settlement::RepositoryMismatch;
        }
        if frames.is_empty() {
            return Settlement::EmptySignedEntry;
        }
        let digest = digest_entry(repo, frames);
        let raw_key = request_key_bytes(key);
        if let Some(record) = self.records.get(&raw_key) {
            if record.digest != digest {
                return Settlement::RequestConflict;
            }
            if !matches!(record.outcome, Outcome::Waiting { .. }) {
                return Settlement::Receipt(receipt(repo, key, record));
            }
        }

        let mut trial = self.ledger.clone();
        let ids: Vec<_> = frames
            .iter()
            .map(|f| parse_frame(f).ok().map(|f| op_id(f.body)))
            .collect();
        let replies: Vec<_> = frames.iter().map(|frame| trial.deliver(frame)).collect();
        let included: BTreeSet<_> = ids.iter().flatten().copied().collect();
        let parked: Vec<_> = included
            .iter()
            .filter(|id| trial.state(id) == Some(State::Parked))
            .copied()
            .collect();
        let mut failure = None;
        let mut first_hold = None;
        for (index, (id, reply)) in ids.iter().copied().zip(&replies).enumerate() {
            let failing = Failing {
                index: u32::try_from(index).unwrap(),
                op: id,
            };
            if let Response::CopyRefused(error) | Response::Rejected(error) = reply {
                failure = Some((error.to_string(), failing));
                break;
            }
            let id = id.unwrap();
            let state = trial.state(&id).unwrap();
            if let State::Rejected(reason) = state {
                failure = Some((reason.name().to_owned(), failing));
                break;
            }
            if state.is_pending() && external_deps(&trial, id, &included).any(|dep| {
                trial.state(dep).is_none()
                    && self.rejected.contains_key(&[key.creating_key.0, dep.0].concat())
                    && !self.records.iter().any(|(record_key, record)| {
                        record_key.starts_with(&key.creating_key.0)
                            && matches!(&record.outcome, Outcome::Waiting { ops } if ops.contains(dep))
                    })
            }) {
                failure = Some(("DependsOnRejectedRequest".to_owned(), failing));
                break;
            }
            if let State::Held(reason) = state {
                first_hold.get_or_insert_with(|| (reason.name().to_owned(), failing));
            }
        }

        let mut missing = BTreeSet::new();
        let outcome = if let Some((code, failing)) = failure.or(first_hold) {
            for id in included {
                if self.ledger.state(&id) != Some(State::Admitted) {
                    self.rejected
                        .entry([key.creating_key.0, id.0].concat())
                        .or_insert_with(|| versioned(&key.request_id));
                }
            }
            Outcome::Rejected {
                code,
                failing: Some(failing),
                detail: Detail::None,
            }
        } else if !parked.is_empty() {
            for id in parked {
                missing.extend(
                    external_deps(&trial, id, &included)
                        .filter(|dep| trial.state(dep) != Some(State::Admitted))
                        .copied(),
                );
            }
            Outcome::Waiting {
                ops: included.into_iter().collect(),
            }
        } else {
            self.delivery.advance(&self.ledger, &trial, time);
            self.ledger = trial;
            self.record_op_times(time);
            Outcome::Committed {
                ops: ids
                    .into_iter()
                    .zip(replies)
                    .map(|(id, reply)| ReceiptOp {
                        id: id.unwrap(),
                        new: matches!(reply, Response::New(_)),
                    })
                    .collect(),
                detail: Detail::None,
            }
        };
        let record = RequestRecord {
            digest,
            form: Form::SignedEntry,
            outcome,
            received: time,
        };
        let answer = if matches!(record.outcome, Outcome::Waiting { .. }) {
            Settlement::Waiting {
                missing: missing.into_iter().collect(),
            }
        } else {
            Settlement::Receipt(receipt(repo, key, &record))
        };
        self.records.insert(raw_key, record);
        answer
    }

    pub fn request_rows(&self) -> [Rows; 4] {
        let mut records = BTreeMap::new();
        let mut pages = BTreeMap::new();
        let mut claims = BTreeMap::new();
        for (key, record) in &self.records {
            let encoded = encode(record).unwrap();
            records.insert(key.to_vec(), encoded.value);
            for page in encoded.pages {
                let page_key = [
                    key.as_slice(),
                    &[page.section as u8],
                    &page.number.to_be_bytes(),
                ]
                .concat();
                pages.insert(page_key, page.value);
            }
            if let Outcome::Waiting { ops } = &record.outcome {
                for id in ops {
                    claims.insert([&key[..32], &id.0, &key[32..]].concat(), vec![]);
                }
            }
        }
        [records, pages, self.rejected.clone(), claims].map(|table| table.into_iter().collect())
    }
}

fn external_deps<'a>(
    trial: &'a Ledger,
    id: OpId,
    included: &'a BTreeSet<OpId>,
) -> impl Iterator<Item = &'a OpId> {
    let op = trial.op(&id).unwrap();
    op.parents
        .iter()
        .chain(op.auth_deps.iter())
        .filter(|dep| !included.contains(dep))
}

pub fn receipt(repo: RepoId, key: RequestKey, record: &RequestRecord) -> Receipt {
    // All model settlements are signed entries with empty detail.
    let encode = encode(record).unwrap();
    let (state, ops) = match &record.outcome {
        Outcome::Committed {
            ops,
            detail: Detail::None,
        } => (ReceiptState::Committed, ops.as_slice()),
        Outcome::Rejected {
            code,
            failing,
            detail: Detail::None,
        } => (
            ReceiptState::Rejected {
                code: code.clone(),
                failing: *failing,
            },
            &[][..],
        ),
        other => panic!("not a signed-entry receipt: {other:?}"),
    };
    Receipt {
        repo,
        key,
        digest: record.digest,
        state,
        op_count: ops.len() as u64,
        detail_tag: 0,
        detail_bytes: 0,
        fingerprint: encode.fingerprint.unwrap(),
        inline_ops: ops.iter().take(1024).copied().collect(),
        inline_detail: Some(vec![]),
    }
}

pub struct Delivery {
    budget: DeliveryBudget,
    generation: Vec<u8>,
    number: u64,
    latest: [u8; 32],
    through: u64,
    predecessor: [u8; 32],
    rows: Rows,
}

impl Delivery {
    fn new(store: &Store, budget: DeliveryBudget) -> Self {
        // The verified generation is random. Derive the reference chain from it.
        let generation = table_value(store, "counters", b"generation");
        assert_eq!(generation.len(), 17);
        assert_eq!(generation[0], 1);
        let initial = Sha256::new()
            .chain_update(b"deve-notebook.delivery\0")
            .chain_update(&generation[1..])
            .finalize()
            .into();
        assert_eq!(budget.max_age_ms, None);
        assert_eq!(budget.total_bytes, u64::MAX);
        Self {
            budget,
            generation,
            number: 0,
            latest: initial,
            through: 0,
            predecessor: initial,
            rows: vec![],
        }
    }

    fn advance(&mut self, before: &Ledger, after: &Ledger, time: Option<u64>) {
        let admissions = &after.admissions()[before.admissions().len()..];
        if admissions.is_empty() {
            return;
        }
        self.number += 1;
        let ids = admissions.iter().map(|(_, id)| *id);
        self.latest = fingerprint(self.latest, self.number, ids.clone());
        let touched = admissions
            .iter()
            .filter(|&&(dag, _)| dag != Target::Repository)
            .map(|&(dag, id)| dag_branch(dag, after.op(&id).unwrap().branch))
            .collect();
        let mut value = delivery_value(self.latest, time, ids, &heads(before), &touched);
        if value.len() > self.budget.row_bytes {
            value.truncate(if time.is_some() { 43 } else { 35 });
            value[1] = 2;
            self.rows.clear();
            self.through = self.number;
            self.predecessor = self.latest;
        }
        self.rows.push((self.number.to_be_bytes().to_vec(), value));
    }

    pub fn rebuilt(&mut self, store: &Store) {
        let next = Self::new(store, self.budget);
        assert_ne!(self.generation, next.generation);
        *self = next;
    }

    pub fn compare(&self, store: &Store) {
        assert_eq!(store.table_rows("delivery").unwrap(), self.rows);
        let (index, delivery): (Vec<_>, Vec<_>) = store
            .table_rows("counters")
            .unwrap()
            .into_iter()
            .partition(|(key, _)| key.starts_with(b"reach_"));
        assert_eq!(
            index,
            [
                (
                    b"reach_L_next_chain".to_vec(),
                    versioned(
                        &(store.table_rows("reach_L_chain").unwrap().len() as u64).to_be_bytes()
                    )
                ),
                (
                    b"reach_L_next_node".to_vec(),
                    versioned(
                        &(store.table_rows("reach_L_node").unwrap().len() as u64).to_be_bytes()
                    )
                ),
                (
                    b"reach_R_next_chain".to_vec(),
                    versioned(
                        &(store.table_rows("reach_R_chain").unwrap().len() as u64).to_be_bytes()
                    )
                ),
                (
                    b"reach_R_next_node".to_vec(),
                    versioned(
                        &(store.table_rows("reach_R_node").unwrap().len() as u64).to_be_bytes()
                    )
                ),
            ]
        );
        assert_eq!(
            delivery,
            [
                (
                    b"evicted_through".to_vec(),
                    versioned(&self.through.to_be_bytes())
                ),
                (b"fp_evicted".to_vec(), versioned(&self.predecessor)),
                (b"generation".to_vec(), self.generation.clone()),
                (
                    b"next_commit".to_vec(),
                    versioned(&(self.number + 1).to_be_bytes())
                ),
            ]
        );
        assert_eq!(
            store.test_retained_delivery_bytes().unwrap(),
            self.rows
                .iter()
                .map(|(_, value)| value.len() as u64)
                .sum::<u64>()
        );
    }
}
