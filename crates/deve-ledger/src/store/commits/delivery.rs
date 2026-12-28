//! Visible heads at a delivery prefix and the single-row transition (P6 N1).

use super::{
    Admission, CommitInfo, DeliveryPosition, DeliveryState, LiveCutInvalid, raw_heads, validate,
    visit_delivery,
};
use crate::State;
use crate::store::disk::{self, ReadRows, Tab};
use crate::store::lifecycle::Versions;
use crate::store::probes::decode_kept;
use crate::store::reach::{Index, Query};
use crate::store::{Reader, Result, StoreError};
use deve_model::{BranchId, Frontier, OpId, Target};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The visible heads of the requested groups at one delivery position.
/// A cache of what the position determines.
#[derive(Debug)]
pub struct DeliveryHeads {
    position: DeliveryPosition,
    heads: Vec<Frontier>,
    // Raw group -> affected input slots. MAIN also feeds every proposal of its DAG.
    affected: HashMap<[u8; 49], Vec<usize>>,
}

/// The visible heads of `groups` at `at`, a position the snapshot of `rows`
/// serves, whose tip is `tip`.
fn heads_at(
    rows: &ReadRows,
    at: DeliveryPosition,
    tip: u64,
    groups: &[(Target, BranchId)],
) -> Result<DeliveryHeads> {
    let mut affected = HashMap::<_, Vec<usize>>::new();
    for (slot, &(target, branch)) in groups.iter().enumerate() {
        if crate::views::has_view(target) {
            affected
                .entry(disk::heads_prefix(target, branch))
                .or_default()
                .push(slot);
            if branch != BranchId::MAIN {
                affected
                    .entry(disk::heads_prefix(target, BranchId::MAIN))
                    .or_default()
                    .push(slot);
            }
        }
    }
    let raw = raw_heads(rows, affected.keys().copied(), at, tip)?;
    let query = Query::new(rows, Index::R);
    let mut heads = Vec::<Frontier>::with_capacity(groups.len());
    for &(target, branch) in groups {
        let key = disk::heads_prefix(target, branch);
        let Some(own) = raw.get(&key) else {
            heads.push(Frontier::root()); // Governance has no branch view.
            continue;
        };
        if branch == BranchId::MAIN {
            heads.push(own.clone());
            continue;
        }
        let first = affected[&key][0];
        if first < heads.len() {
            heads.push(heads[first].clone());
            continue;
        }
        let main = &raw[&disk::heads_prefix(target, BranchId::MAIN)];
        let mut visible = own.iter().copied().collect::<Vec<_>>();
        'main: for &id in main.iter() {
            for &proposal in own.iter() {
                if query.head_covers(proposal, id)? {
                    continue 'main;
                }
            }
            visible.push(id);
        }
        heads.push(visible.into_iter().collect());
    }
    Ok(DeliveryHeads {
        position: at,
        heads,
        affected,
    })
}

/// A bound on what a set of heads holds on the heap: the nodes of a B-tree of
/// its names at their emptiest, spare room included. It describes the pinned
/// toolchain's std, and a test holds it against the allocator.
pub fn frontier_heap_bytes(set: &Frontier) -> usize {
    if set.is_empty() {
        return 0;
    }
    // The parent pointer, two `u16` and eleven names.
    let leaf = (12 + 11 * size_of::<OpId>()).next_multiple_of(8);
    let nodes = 1 + (set.len() - 1) / 5;
    let inner = match nodes {
        1 => 0,
        _ => 1 + nodes.saturating_sub(3) / 6,
    };
    nodes * leaf + inner * 12 * size_of::<usize>()
}

impl DeliveryHeads {
    /// The applied delivery prefix.
    pub fn position(&self) -> DeliveryPosition {
        self.position
    }

    /// A bound on what this holds on the heap: the sets, their list and the
    /// index of the groups they follow.
    pub fn heap_bytes(&self) -> usize {
        let sets: usize = self.heads.iter().map(frontier_heap_bytes).sum();
        // The index loses no entry: a table keeps one bucket in eight empty,
        // one in the smallest.
        let index = match self.affected.capacity() {
            0 => 0,
            n => {
                let buckets = if n < 8 { n + 1 } else { n / 7 * 8 };
                (buckets * size_of::<([u8; 49], Vec<usize>)>()).next_multiple_of(16) + buckets + 16
            }
        };
        let slots: usize = self.affected.values().map(Vec::capacity).sum();
        sets + index + slots * size_of::<usize>() + self.heads.capacity() * size_of::<Frontier>()
    }

    /// One visible head set per requested (target, branch), in input order.
    pub fn heads(&self) -> &[Frontier] {
        &self.heads
    }
}

impl crate::store::ReadCut<'_> {
    /// Check a complete S2 transition before exposing any first admission.
    /// Visit up to 256 headers starting at offset. The final callback flag
    /// marks the last admission of the whole row. Never advance to the
    /// returned position until that admission is consumed. None means tip.
    pub fn visit_commit(
        &self,
        at: DeliveryPosition,
        offset: usize,
        mut visit: impl FnMut(OpId, u16, bool) -> Result<bool>,
    ) -> Result<std::result::Result<Option<DeliveryPosition>, LiveCutInvalid>> {
        use sha2::{Digest, Sha256};
        let rows = self.delivery_rows();
        let tip = match validate(rows, at)? {
            Ok(tip) => tip,
            Err(reason) => return Ok(Err(reason)),
        };
        if at.number == tip {
            return Ok(Ok(None));
        }
        let number = at.number + 1;
        let value = rows.required(Tab::Delivery, &number.to_be_bytes())?;
        let row = visit_delivery(value.value(), |_, _| {})?;
        // CommitInfo::follows, directly over the borrowed IDs in wire order.
        let fingerprint: [u8; 32] = Sha256::new()
            .chain_update(super::TAG)
            .chain_update(at.fingerprint)
            .chain_update(number.to_be_bytes())
            .chain_update((row.admissions.len() as u64).to_be_bytes())
            .chain_update(row.admissions.as_flattened())
            .finalize()
            .into();
        if offset >= row.admissions.len() || row.fingerprint != fingerprint {
            return Ok(Err(LiveCutInvalid::PrefixMismatch));
        }
        for (i, &raw) in row.admissions[offset..].iter().take(256).enumerate() {
            let id = OpId(raw);
            let record = rows
                .record(&id)?
                .filter(|r| r.state == State::Admitted)
                .ok_or(StoreError::StoreCorrupt("delivery admission"))?;
            if !visit(
                id,
                record.header.rules,
                offset + i + 1 == row.admissions.len(),
            )? {
                break;
            }
        }
        Ok(Ok(Some(DeliveryPosition {
            number,
            fingerprint,
            ..at
        })))
    }
}

/// One commit.
#[derive(Debug)]
pub struct DeliveryStep {
    /// Position after this commit.
    pub position: DeliveryPosition,
    /// First admissions in admission order, including those outside the requested groups.
    pub admissions: Vec<OpId>,
    /// Input index, in ascending order, and previous visible heads for each changed group.
    pub before: Vec<(usize, Frontier)>,
}

impl Reader {
    /// Open visible heads at a resumable position, using one committed snapshot.
    pub fn delivery_heads(
        &self,
        at: DeliveryPosition,
        groups: &[(Target, BranchId)],
    ) -> Result<std::result::Result<DeliveryHeads, LiveCutInvalid>> {
        self.read(|rows| {
            Ok(match validate(rows, at)? {
                Ok(tip) => Ok(heads_at(rows, at, tip, groups)?),
                Err(reason) => Err(reason),
            })
        })
    }

    /// Open visible heads at the latest position: the position and the heads
    /// come from one committed snapshot.
    pub fn delivery_tip_heads(&self, groups: &[(Target, BranchId)]) -> Result<DeliveryHeads> {
        self.read(|rows| {
            let state = DeliveryState::read(rows)?;
            let at = DeliveryPosition {
                generation: state.generation,
                number: state.tip,
                fingerprint: state.fingerprint(rows, state.tip)?,
            };
            heads_at(rows, at, state.tip, groups)
        })
    }

    /// The commit after `at`, as the proof [`Reader::update_text`] and
    /// [`Reader::update_tree`] take, or `None` at the tip. One snapshot
    /// validates `at` and reads the delivery row and each admission's record
    /// header; no frame is decoded.
    pub fn delivery_commit(
        &self,
        at: DeliveryPosition,
    ) -> Result<std::result::Result<Option<CommitInfo>, LiveCutInvalid>> {
        self.read(|rows| {
            let tip = match validate(rows, at)? {
                Ok(tip) => tip,
                Err(reason) => return Ok(Err(reason)),
            };
            if at.number == tip {
                return Ok(Ok(None));
            }
            let number = at.number + 1;
            let value = rows.required(Tab::Delivery, &number.to_be_bytes())?;
            let row = visit_delivery(value.value(), |_, _| {})?;
            let admissions = row
                .admissions
                .iter()
                .map(|&id| {
                    let id = OpId(id);
                    let header = rows
                        .record(&id)?
                        .filter(|r| r.state == State::Admitted)
                        .ok_or(StoreError::StoreCorrupt("delivery admission"))?
                        .header;
                    Ok(Admission {
                        id,
                        target: header.target,
                        branch: header.branch,
                    })
                })
                .collect::<Result<_>>()?;
            Ok(Ok(Some(CommitInfo {
                generation: at.generation,
                number,
                fingerprint: row.fingerprint,
                admissions,
            })))
        })
    }

    /// Advance by one commit, or return `None` at the tip. Errors leave the cache intact.
    pub fn advance_delivery(
        &self,
        heads: &mut DeliveryHeads,
    ) -> Result<std::result::Result<Option<DeliveryStep>, LiveCutInvalid>> {
        let prepared = self.read(|rows| {
            let at = heads.position;
            let tip = match validate(rows, at)? {
                Ok(tip) => tip,
                Err(reason) => return Ok(Err(reason)),
            };
            if at.number == tip {
                return Ok(Ok(None));
            }
            let number = at.number + 1;
            let value = rows.required(Tab::Delivery, &number.to_be_bytes())?;
            let mut relevant = false;
            let row = visit_delivery(value.value(), |group, _| {
                relevant |= heads.affected.contains_key(&group);
            })?;
            let admissions: Vec<_> = row.admissions.iter().copied().map(OpId).collect();
            let mut changed = BTreeMap::new();
            if relevant {
                heads.prepare(rows, &self.versions, &admissions, &mut changed)?;
            }

            let position = DeliveryPosition {
                number,
                fingerprint: row.fingerprint,
                ..at
            };
            Ok(Ok(Some((position, admissions, changed))))
        })?;
        // Even a successful snapshot can fail the final disk check in read_result.
        // Only now publish the step, moving each old set out once.
        let (position, admissions, changed) = match prepared {
            Err(reason) => return Ok(Err(reason)),
            Ok(None) => return Ok(Ok(None)),
            Ok(Some(step)) => step,
        };
        let before = changed
            .into_iter()
            .map(|(slot, set)| {
                let next = set.into_iter().collect();
                (slot, std::mem::replace(&mut heads.heads[slot], next))
            })
            .collect();
        heads.position = position;
        Ok(Ok(Some(DeliveryStep {
            position,
            admissions,
            before,
        })))
    }
}

impl DeliveryHeads {
    fn prepare(
        &self,
        rows: &ReadRows,
        versions: &Versions,
        admissions: &[OpId],
        changed: &mut BTreeMap<usize, BTreeSet<OpId>>,
    ) -> Result<()> {
        for &id in admissions {
            let record = rows
                .record(&id)?
                .filter(|r| r.state == State::Admitted)
                .ok_or(StoreError::StoreCorrupt("delivery admission"))?;
            let header = &record.header;
            let key = disk::heads_prefix(header.target, header.branch);
            let Some(slots) = self.affected.get(&key) else {
                continue;
            };
            let frame = rows.frame(&id, &record)?;
            let decoded = decode_kept(versions, frame.value())?;
            if decoded.id != id || disk::header(&decoded.op) != *header {
                return Err(StoreError::StoreCorrupt("delivery frame"));
            }
            for &slot in slots {
                let visible = changed
                    .entry(slot)
                    .or_insert_with(|| self.heads[slot].iter().copied().collect());
                // This relies on BranchViolation keeping the visible prefix closed under parents,
                // so allowing MAIN to take a proposal parent would require R probes again.
                for parent in decoded.op.parents.iter() {
                    visible.remove(parent);
                }
                visible.insert(id);
            }
        }
        Ok(())
    }
}
