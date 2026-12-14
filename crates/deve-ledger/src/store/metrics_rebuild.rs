//! Counts successful logical operations during rebuild and compares answers.

use super::disk::{DocRow, OpRecord, ReadRows, Tab, WriteRows};
use super::{Result, Store, StoreError, bytes, engine, reach};
use crate::State;
use deve_crdt::{text::TextReplica, tree::TreeReplica};
use deve_model::{NodeId, Op, OpId};
use redb::{ReadableDatabase, ReadableTable};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{BTreeSet, VecDeque};

thread_local! {
    static WORK: Cell<Option<[u64; 6]>> = const { Cell::new(None) };
}

pub(super) fn count(slot: usize) {
    if let Some(mut work) = WORK.get() {
        work[slot] += 1;
        WORK.set(Some(work));
    }
}

pub(super) fn counting() -> bool {
    WORK.get().is_some()
}

/// One sampled questioner and its frozen pre-rebuild candidates.
pub struct MembershipSample {
    /// Admitted op whose dependency closure is queried.
    pub op: OpId,
    /// Candidates, excluding self and both kinds of direct dependency.
    pub candidates: Vec<OpId>,
    /// Number known to be transitive L ancestors from signed dependencies.
    pub transitive_l: usize,
    /// Number known to be transitive R ancestors from signed parents.
    pub transitive_r: usize,
    /// Number incomparable in both directions in the pre-rebuild L index.
    pub concurrent_l: usize,
}

/// Components of the digest, to localize a rebuild difference.
#[derive(PartialEq, Eq)]
pub struct AnswerDigest {
    /// All stable table bytes and the complete visible/control results.
    pub stable: [u8; 32],
    /// All counter keys and values except the delivery prefix's four counters.
    pub counters: [u8; 32],
    /// The counter rows included in the digest, for comparing a mismatch.
    pub counter_rows: Vec<(Vec<u8>, Vec<u8>)>,
    /// Fixed op/candidate identities and the answers in both indexes.
    pub membership: [u8; 32],
    /// Digest of all three components in field order.
    pub combined: [u8; 32],
}

impl MembershipSample {
    /// Desired candidate count. Tiny or highly comparable graphs may have fewer.
    pub const K: usize = 8;
    /// Sample one questioner at this stride in admitted OpId order.
    pub const STRIDE: usize = 997;
}

fn admitted_op(store: &Store, rows: &ReadRows, id: OpId) -> Result<Op> {
    let record = rows
        .record(&id)?
        .filter(|record| record.state == State::Admitted)
        .ok_or(StoreError::StoreCorrupt("measurement admitted op"))?;
    let frame = rows.frame(&id, &record)?;
    Ok(super::probes::decode_kept(&store.versions, frame.value())?.op)
}

fn transitive_candidates(
    store: &Store,
    rows: &ReadRows,
    op: &Op,
    index: reach::Index,
    excluded: &BTreeSet<OpId>,
) -> Result<Vec<OpId>> {
    let deps = |op: &Op| -> Vec<OpId> {
        op.parents
            .iter()
            .chain(op.auth_deps.iter().filter(|_| index == reach::Index::L))
            .copied()
            .collect()
    };
    let mut next = VecDeque::from(deps(op));
    let mut seen = BTreeSet::new();
    let mut found = Vec::new();
    while let Some(id) = next.pop_front() {
        if !seen.insert(id) {
            continue;
        }
        if !excluded.contains(&id) {
            found.push(id);
            if found.len() == 2 {
                break;
            }
        }
        next.extend(deps(&admitted_op(store, rows, id)?));
    }
    Ok(found)
}

impl Store {
    /// Runs the ordinary rebuild. Returns projection frame reads, operation
    /// row reads, reach writes, request headers, claim pages and tree log rows.
    pub fn metrics_rebuild(&mut self) -> Result<[u64; 6]> {
        struct Restore(Option<[u64; 6]>);
        impl Drop for Restore {
            fn drop(&mut self) {
                WORK.set(self.0);
            }
        }
        let _restore = Restore(WORK.replace(Some([0; 6])));
        self.rebuild_derived()?;
        Ok(WORK.get().unwrap())
    }

    /// Freeze membership questions from the pre-rebuild committed cut.
    pub fn metrics_membership_samples(&self) -> Result<Vec<MembershipSample>> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            let mut admitted = Vec::new();
            for entry in rows[Tab::Ops].iter()? {
                let (key, value) = entry?;
                if OpRecord::decode(value.value())?.state == State::Admitted {
                    admitted.push(OpId(bytes::fixed(key.value())?));
                }
            }
            let query = reach::Query::new(&rows, reach::Index::L);
            let mut samples = Vec::new();
            for (i, &id) in admitted
                .iter()
                .enumerate()
                .step_by(MembershipSample::STRIDE)
            {
                let op = admitted_op(self, &rows, id)?;
                let excluded = op
                    .parents
                    .iter()
                    .chain(op.auth_deps.iter())
                    .copied()
                    .chain([id])
                    .collect::<BTreeSet<_>>();
                let l = transitive_candidates(self, &rows, &op, reach::Index::L, &excluded)?;
                let r = transitive_candidates(self, &rows, &op, reach::Index::R, &excluded)?;
                let mut candidates = l.clone();
                candidates.extend(r.iter().copied().filter(|candidate| !l.contains(candidate)));
                let mut concurrent_l = 0;
                let mut spare = Vec::new();
                // Rotate an evenly spaced draw over the entire admitted set.
                let draw = admitted.len().min(256);
                for j in 0..draw {
                    let candidate = admitted[(i + (j * admitted.len()) / draw) % admitted.len()];
                    if excluded.contains(&candidate) || candidates.contains(&candidate) {
                        continue;
                    }
                    if !query.member(&op, candidate)?
                        && !query.member(&admitted_op(self, &rows, candidate)?, id)?
                    {
                        concurrent_l += 1;
                        candidates.push(candidate);
                        if candidates.len() == MembershipSample::K {
                            break;
                        }
                    } else if spare.len() < MembershipSample::K {
                        spare.push(candidate);
                    }
                }
                let missing = MembershipSample::K - candidates.len();
                candidates.extend(spare.into_iter().take(missing));
                samples.push(MembershipSample {
                    op: id,
                    candidates,
                    transitive_l: l.len(),
                    transitive_r: r.len(),
                    concurrent_l,
                });
            }
            Ok(samples)
        })
    }

    /// Hash stable rows, full visible/control results and fixed L/R questions.
    pub fn metrics_answer_digest(&self, samples: &[MembershipSample]) -> Result<AnswerDigest> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            let mut hash = Sha256::new();
            let mut counters = Sha256::new();
            let mut counter_rows = Vec::new();
            for &tab in Tab::ALL {
                if tab.name().starts_with("reach_") || tab == Tab::Delivery {
                    continue;
                }
                let digest = if tab == Tab::Counters {
                    &mut counters
                } else {
                    &mut hash
                };
                feed(digest, tab.name().as_bytes());
                for entry in rows[tab].iter()? {
                    let (key, value) = entry?;
                    if tab == Tab::Counters
                        && super::commits::DELIVERY_COUNTERS.contains(&key.value())
                    {
                        continue;
                    }
                    if tab == Tab::Counters {
                        counter_rows.push((key.value().to_vec(), value.value().to_vec()));
                    }
                    feed(digest, key.value());
                    feed(digest, value.value());
                }
            }
            feed(&mut hash, format!("{:?}", self.tree.nodes()).as_bytes());
            feed(&mut hash, format!("{:?}", self.tree.undone()).as_bytes());
            feed(&mut hash, format!("{:?}", self.tree.control()).as_bytes());
            for entry in rows[Tab::Docs].iter()? {
                let (key, value) = entry?;
                if DocRow::decode(value.value())?.next_seq == 0 {
                    continue;
                }
                let doc = NodeId(bytes::fixed(key.value())?);
                let text = engine::load_text(&rows, &self.versions, doc)?.replica;
                feed(&mut hash, &doc.0);
                feed(&mut hash, format!("{:?}", text.visible()).as_bytes());
                feed(&mut hash, format!("{:?}", text.undone()).as_bytes());
                feed(&mut hash, format!("{:?}", text.control()).as_bytes());
            }
            let mut membership = Sha256::new();
            for sample in samples {
                let op = admitted_op(self, &rows, sample.op)?;
                feed(&mut membership, &sample.op.0);
                feed(
                    &mut membership,
                    &(sample.candidates.len() as u64).to_le_bytes(),
                );
                let l = reach::Query::new(&rows, reach::Index::L);
                let r = reach::Query::new(&rows, reach::Index::R);
                for &candidate in &sample.candidates {
                    feed(&mut membership, &candidate.0);
                    membership.update([
                        u8::from(l.member(&op, candidate)?),
                        u8::from(r.member(&op, candidate)?),
                    ]);
                }
            }
            let stable: [u8; 32] = hash.finalize().into();
            let counters: [u8; 32] = counters.finalize().into();
            let membership: [u8; 32] = membership.finalize().into();
            let mut whole = Sha256::new();
            for part in [&stable, &counters, &membership] {
                feed(&mut whole, part);
            }
            Ok(AnswerDigest {
                stable,
                counters,
                counter_rows,
                membership,
                combined: whole.finalize().into(),
            })
        })
    }

    /// Negative control for a disposable copy. Make one transitive L ancestor
    /// have an unallocated chain while keeping its primary op and L row decodable.
    pub fn metrics_corrupt_l_chain(&mut self, id: OpId) -> Result<()> {
        self.active_write()?;
        let txn = super::immediate(&self.db)?;
        {
            let mut rows = WriteRows::write(&txn)?;
            let mut row = rows.required(Tab::ReachLOp, &id.0)?.value().to_vec();
            // reach/disk.rs's read_op: version byte, then eight-byte chain.
            row.get_mut(1..9)
                .ok_or(StoreError::StoreCorrupt("measurement L chain"))?
                .copy_from_slice(&u64::MAX.to_be_bytes());
            rows.put(Tab::ReachLOp, &id.0, &row)?;
        }
        super::commit(txn)
    }
}

fn feed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
