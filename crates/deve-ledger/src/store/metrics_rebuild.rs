//! Counts successful logical operations during rebuild and compares answers.

use super::disk::{DocRow, OpRecord, ReadRows, Tab, WriteRows};
use super::{Result, Store, StoreError, bytes, engine, reach};
use crate::State;
use deve_crdt::{text::TextReplica, tree::TreeReplica};
use deve_model::{NodeId, Op, OpId, Target};
use redb::{ReadableDatabase, ReadableTable, ReadableTableMetadata};
use sha2::{Digest, Sha256};
use std::cell::Cell;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

thread_local! {
    static WORK: Cell<Option<[u64; 6]>> = const { Cell::new(None) };
}

pub(super) fn count(slot: usize) {
    #[cfg(feature = "testkit")]
    crate::store::crash::count_hook(|c| c.metrics_rebuild_count += 1);
    if let Some(mut work) = WORK.get() {
        work[slot] += 1;
        WORK.set(Some(work));
    }
}

pub(super) fn counting() -> bool {
    #[cfg(feature = "testkit")]
    crate::store::crash::count_hook(|c| c.metrics_rebuild_counting += 1);
    WORK.get().is_some()
}

/// One sampled questioner and its frozen pre-rebuild candidates.
pub struct MembershipSample {
    /// Admitted op whose dependency closure is queried.
    pub op: OpId,
    /// Candidates, excluding self and both kinds of direct dependency.
    pub candidates: Vec<OpId>,
    /// Known transitive L ancestors from signed dependencies.
    pub transitive_l: Vec<OpId>,
    /// Known transitive R ancestors from signed parents.
    pub transitive_r: Vec<OpId>,
    /// Number incomparable in both directions in the pre-rebuild L index.
    pub concurrent_l: usize,
    /// Subset of `concurrent_l` from the questioner's document.
    pub same_document_concurrent_l: usize,
}

/// Components of the digest, to localize a rebuild difference.
pub struct AnswerDigest {
    /// All stable table bytes and the complete visible/control results.
    pub stable: [u8; 32],
    /// Fixed op/candidate identities and the answers in both indexes.
    pub membership: [u8; 32],
    /// False answers for signed transitive ancestors, separately for L and R.
    pub false_transitive_l_r: [usize; 2],
    /// Positive non-direct queries requiring a trie hit, separately for L and R.
    pub cross_chain_positive_l_r: [usize; 2],
}

/// Reach allocation rows on the same snapshot as the admitted population.
#[derive(PartialEq, Eq)]
pub struct ReachAllocation {
    /// Number of admitted operations, from the primary DAG log.
    pub admitted: u64,
    /// L then R, each with op rows, chain rows, node rows, sum of chain lengths,
    /// next chain and next node.
    pub l_r: [[u64; 6]; 2],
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

fn draw(ids: &[OpId], offset: usize) -> impl Iterator<Item = OpId> + '_ {
    let count = ids.len().min(256);
    (0..count).map(move |i| ids[(offset + i * ids.len() / count) % ids.len()])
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
            let mut by_doc = BTreeMap::<_, Vec<_>>::new();
            for entry in rows[Tab::Ops].iter()? {
                let (key, value) = entry?;
                let record = OpRecord::decode(value.value())?;
                if record.state == State::Admitted {
                    let id = OpId(bytes::fixed(key.value())?);
                    admitted.push(id);
                    if let Target::Doc(doc) = record.header.target {
                        by_doc.entry(doc).or_default().push(id);
                    }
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
                let mut same_document_concurrent_l = 0;
                let mut spare = Vec::new();
                let local = match op.target {
                    Target::Doc(doc) => by_doc[&doc].as_slice(),
                    _ => &[],
                };
                // Reserve up to two same-document pairs, then draw globally.
                let local_draw = draw(local, i).map(|id| (id, true));
                let global_draw = draw(&admitted, i).map(|id| (id, false));
                for (candidate, local) in local_draw.chain(global_draw) {
                    if (local && same_document_concurrent_l >= 2)
                        || excluded.contains(&candidate)
                        || candidates.contains(&candidate)
                    {
                        continue;
                    }
                    if !query.member(&op, candidate)? {
                        let other = admitted_op(self, &rows, candidate)?;
                        if !query.member(&other, id)? {
                            concurrent_l += 1;
                            same_document_concurrent_l += usize::from(
                                matches!(op.target, Target::Doc(_)) && op.target == other.target,
                            );
                            candidates.push(candidate);
                            if candidates.len() == MembershipSample::K {
                                break;
                            }
                            continue;
                        }
                    }
                    if spare.len() < MembershipSample::K && !spare.contains(&candidate) {
                        spare.push(candidate);
                    }
                }
                let missing = MembershipSample::K - candidates.len();
                candidates.extend(spare.into_iter().take(missing));
                samples.push(MembershipSample {
                    op: id,
                    candidates,
                    transitive_l: l,
                    transitive_r: r,
                    concurrent_l,
                    same_document_concurrent_l,
                });
            }
            Ok(samples)
        })
    }

    /// Read both indexes' allocation counters and their corresponding row invariants.
    pub fn metrics_reach_allocation(&self) -> Result<ReachAllocation> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            Ok(ReachAllocation {
                admitted: rows[Tab::DagLog].len()?,
                l_r: [
                    reach::Index::L.allocation(&rows)?,
                    reach::Index::R.allocation(&rows)?,
                ],
            })
        })
    }

    /// Hash stable rows, full visible/control results and fixed L/R questions.
    pub fn metrics_answer_digest(&self, samples: &[MembershipSample]) -> Result<AnswerDigest> {
        self.run_read(|| {
            let txn = self.db.begin_read()?;
            let rows = ReadRows::read(&txn)?;
            let mut hash = Sha256::new();
            for &tab in Tab::ALL {
                if tab.name().starts_with("reach_") || tab == Tab::Delivery {
                    continue;
                }
                feed(&mut hash, tab.name().as_bytes());
                for entry in rows[tab].iter()? {
                    let (key, value) = entry?;
                    if tab == Tab::Counters
                        && (super::commits::DELIVERY_COUNTERS.contains(&key.value())
                            || reach::Index::L.has_allocation_counter(key.value())
                            || reach::Index::R.has_allocation_counter(key.value()))
                    {
                        continue;
                    }
                    feed(&mut hash, key.value());
                    feed(&mut hash, value.value());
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
            let mut false_transitive_l_r = [0; 2];
            let mut cross_chain_positive_l_r = [0; 2];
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
                    for (i, (query, known)) in
                        [(&l, &sample.transitive_l), (&r, &sample.transitive_r)]
                            .into_iter()
                            .enumerate()
                    {
                        let answer = query.member(&op, candidate)?;
                        membership.update([u8::from(answer)]);
                        if answer {
                            cross_chain_positive_l_r[i] +=
                                usize::from(query.metrics_requires_trie_hit(&op, candidate)?);
                        } else {
                            false_transitive_l_r[i] += usize::from(known.contains(&candidate));
                        }
                    }
                }
            }
            Ok(AnswerDigest {
                stable: hash.finalize().into(),
                membership: membership.finalize().into(),
                false_transitive_l_r,
                cross_chain_positive_l_r,
            })
        })
    }

    /// Copy-only negative control. Permanently corrupts one L row on the
    /// disposable store copy. Never call on a live store or retained input.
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
        let result = super::commit(txn);
        self.write_exit(result.is_err());
        result
    }
}

fn feed(hash: &mut Sha256, bytes: &[u8]) {
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
}
