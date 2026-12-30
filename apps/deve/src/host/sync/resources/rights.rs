//! Committed projection. Only the writer replaces it. No frame bytes survive
//! here. A missing or oversized projection disables peers, never local edits.
use deve_ledger::{
    State,
    store::{Pending, Reader, StoreError},
};
use deve_model::{
    OpId, Payload, SignerKey, Target,
    wire::sync::{Slot, Verdict},
};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const RESERVE: u64 = 4 << 20;
// Bound root metadata separately from staged frame bytes. Refuse the
// exchange rather than truncate an index that might contain a revocation.
pub(super) const MAX_ROOTS: usize = 32768;
const MAX_EDGES: usize = 131072;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Grant {
        key: SignerKey,
        main: bool,
        end: u64,
    },
    Revoke(OpId),
}
impl Kind {
    pub fn of(p: &Payload) -> Option<Self> {
        match p {
            Payload::Grant(g) => Some(Self::Grant {
                key: g.grantee,
                main: g.main,
                end: g.lease_term,
            }),
            Payload::Revocation(r) => Some(Self::Revoke(r.grant)),
            _ => None,
        }
    }
    fn names(self, peer: SignerKey) -> bool {
        matches!(self, Self::Grant{key,..} if peer==key)
    }
}
pub(super) struct Record {
    pub slot: Slot,
    pub kind: Kind,
    pub admitted: bool,
    pub past: Vec<OpId>,
}

#[derive(Default)]
pub(super) struct Rights {
    pub records: BTreeMap<OpId, Record>,
    // Retain just the run for a rejected ID. It cannot establish trust.
    rejected: BTreeMap<OpId, bool>,
    revoked: BTreeSet<OpId>,
    pub pending: Pending,
    pub unavailable: bool,
    // The refused input may include a revocation. Keep exchanging signed
    // roots with known keys, defer only the final decision until room returns.
    pub blocked_at: Option<u64>,
}
pub(super) type Shown = Vec<(OpId, Kind)>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Trust {
    All,
    Former,
    Stranger,
}

#[cfg(test)]
thread_local! {
    pub(in crate::host::sync) static CHECKED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

pub(in crate::host::sync) fn live(term: Option<u64>, now: Option<u64>) -> bool {
    term.is_some_and(|end| end == 0 || now.is_some_and(|t| t < end))
}

impl Rights {
    pub fn is_revocation(&self, id: OpId) -> Option<bool> {
        self.records
            .get(&id)
            .map(|r| matches!(r.kind, Kind::Revoke(_)))
            .or_else(|| self.rejected.get(&id).copied())
    }
    pub fn has_offer(&self, slots: &[Slot]) -> bool {
        #[cfg(test)]
        CHECKED.set(CHECKED.get() + slots.len());
        slots.iter().all(|s| self.records.contains_key(&s.id))
    }
    fn fits_next(&self, edges: usize) -> bool {
        edges <= MAX_EDGES && self.records.len() + self.rejected.len() < MAX_ROOTS
    }
    pub fn read(reader: &Reader, root: SignerKey) -> Result<Self, StoreError> {
        reader.at_cut(|cut| {
            let mut rights = Self::default();
            let mut edges = 0;
            let mut collect = |id: OpId| {
                let Some((state, received)) = cut.authority_record(id)? else {
                    return Ok(true);
                };
                let (len, decoded) = cut
                    .original(id, |b| {
                        (b.len(), deve_ledger::decode_frame(b).ok().map(|(d, _)| d))
                    })?
                    .ok_or(StoreError::StoreCorrupt("missing authority original"))?;
                let Some(d) = decoded else {
                    rights.unavailable = true;
                    return Ok(false);
                };
                if d.op.signer != root {
                    return Ok(true);
                }
                let Some(kind) = Kind::of(&d.op.payload) else {
                    return Ok(true);
                };
                if state.is_pending() {
                    rights.pending.rows += 1;
                    rights.pending.bytes += len as u64;
                }
                edges += d.op.parents.len() + d.op.auth_deps.len();
                if !rights.fits_next(edges) {
                    rights.unavailable = true;
                    return Ok(false);
                }
                if matches!(state, State::Rejected(_)) {
                    rights.rejected.insert(id, matches!(kind, Kind::Revoke(_)));
                    return Ok(true);
                }
                if let Kind::Revoke(id) = kind {
                    rights.revoked.insert(id);
                }
                rights.records.insert(
                    id,
                    Record {
                        slot: Slot {
                            id,
                            length: len as u32,
                            received,
                        },
                        kind,
                        admitted: state == State::Admitted,
                        past: d
                            .op
                            .parents
                            .iter()
                            .chain(d.op.auth_deps.iter())
                            .copied()
                            .collect(),
                    },
                );
                Ok(true)
            };
            cut.visit_history(Target::Repository, None, |_, id| collect(id))?;
            let mut ids = Vec::new();
            cut.visit_pending_ids(MAX_ROOTS, |id| {
                ids.push(id);
                true
            })?;
            if ids.len() > MAX_ROOTS {
                rights.unavailable = true
            } else {
                for id in ids {
                    if !collect(id)? {
                        break;
                    }
                }
            }
            Ok(rights)
        })
    }
    // Zero means no end. A missing clock admits only that case.
    fn term(&self, id: OpId, kind: Kind, peer: SignerKey) -> Option<u64> {
        match kind {
            Kind::Grant {
                key,
                main: true,
                end,
            } if key == peer && !self.revoked.contains(&id) && !self.rejected.contains_key(&id) => {
                Some(end)
            }
            _ => None,
        }
    }
    fn live(&self, id: OpId, kind: Kind, peer: SignerKey, now: Option<u64>) -> bool {
        live(self.term(id, kind, peer), now)
    }
    pub fn live_ids(&self, key: SignerKey, now: Option<u64>) -> impl Iterator<Item = OpId> + '_ {
        self.records
            .values()
            .filter(move |r| self.live(r.slot.id, r.kind, key, now))
            .map(|r| r.slot.id)
    }
    pub fn own(&self, key: SignerKey, now: Option<u64>) -> Vec<Slot> {
        let mut slots: Vec<_> = self
            .records
            .values()
            .filter_map(|r| {
                if let Kind::Grant { end, .. } = r.kind
                    && self.live(r.slot.id, r.kind, key, now)
                {
                    Some((std::cmp::Reverse((end == 0, end)), r.slot.clone()))
                } else {
                    None
                }
            })
            .collect();
        slots.sort_by_key(|s| s.0);
        let mut left = 65536usize;
        slots
            .into_iter()
            .map(|(_, slot)| slot)
            .take_while(|s| {
                if s.length as usize > left {
                    return false;
                }
                left -= s.length as usize;
                true
            })
            .collect()
    }
    pub fn trust(&self, peer: SignerKey, shown: &[(OpId, Kind)], now: Option<u64>) -> Trust {
        self.disclosure(peer, shown)(now)
    }
    // Between publications only the clock can change trust. Keep the
    // latest term, not a verdict, so expiry and a missing clock both work.
    pub fn disclosure(
        &self,
        peer: SignerKey,
        shown: &[(OpId, Kind)],
    ) -> impl Fn(Option<u64>) -> Trust + use<> {
        let term = self
            .records
            .values()
            .map(|r| (r.slot.id, r.kind))
            .chain(shown.iter().copied())
            .filter_map(|(id, k)| self.term(id, k, peer))
            .max_by_key(|&end| (end == 0, end));
        let named = self
            .records
            .values()
            .any(|r| r.admitted && r.kind.names(peer));
        let unavailable = self.unavailable;
        move |now| {
            if unavailable {
                Trust::Stranger
            } else if live(term, now) {
                Trust::All
            } else if named {
                Trust::Former
            } else {
                Trust::Stranger
            }
        }
    }
    pub fn offer(&self, peer: SignerKey, trust: Trust) -> Vec<Slot> {
        let mut ids = BTreeSet::new();
        if trust == Trust::All {
            ids.extend(self.records.keys().copied())
        }
        if trust == Trust::Former {
            let mut todo:Vec<_>=self.records.iter().filter_map(|(&id,r)|
                matches!(r.kind,Kind::Revoke(g) if self.records.get(&g).is_some_and(|r|r.kind.names(peer))).then_some(id)).collect();
            while let Some(id) = todo.pop() {
                if let Some(r) = self.records.get(&id)
                    && ids.insert(id)
                {
                    todo.extend(r.past.iter().copied())
                }
            }
        }
        let mut out: Vec<_> = ids
            .into_iter()
            .map(|i| self.records[&i].slot.clone())
            .collect();
        out.sort_by_key(|s| !matches!(self.records[&s.id].kind, Kind::Revoke(_)));
        out
    }
    pub fn verdict(&self, me: SignerKey, peer: SignerKey, now: Option<u64>) -> Verdict {
        if self.unavailable || self.blocked_at.is_some() || self.pending.bytes >= RESERVE {
            return Verdict::Full;
        }
        if !live(self.latest(me, true), now) {
            Verdict::NoLocalGrant
        } else if !live(self.latest(peer, false), now) {
            Verdict::NoPeerGrant
        } else {
            Verdict::Yes
        }
    }
    /// The last end of a grant to `key`. Our own need not be admitted yet.
    fn latest(&self, key: SignerKey, local: bool) -> Option<u64> {
        self.records
            .values()
            .filter(|r| local || r.admitted)
            .filter_map(|r| self.term(r.slot.id, r.kind, key))
            .max_by_key(|&end| (end == 0, end))
    }
    /// Without another change of the rights, the verdict stays Yes until then.
    pub fn until(&self, me: SignerKey, peer: SignerKey, now: Option<u64>) -> Option<u64> {
        if self.verdict(me, peer, now) != Verdict::Yes {
            return None;
        }
        let ends = [self.latest(me, true)?, self.latest(peer, false)?];
        Some(ends.into_iter().filter(|&end| end != 0).min().unwrap_or(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn grant(n: u8, key: SignerKey, end: u64, admitted: bool) -> Record {
        Record {
            kind: Kind::Grant {
                key,
                end,
                main: true,
            },
            slot: Slot {
                id: OpId([n; 32]),
                length: 400,
                received: None,
            },
            admitted,
            past: vec![],
        }
    }
    #[test]
    fn projection_includes_the_last_slot() {
        let mut rights = Rights::default();
        for i in 0..MAX_ROOTS {
            assert!(rights.fits_next(MAX_EDGES));
            assert!(!rights.fits_next(MAX_EDGES + 1));
            let mut id = OpId([0; 32]);
            id.0[..4].copy_from_slice(&(i as u32).to_be_bytes());
            if i % 2 == 0 {
                rights.rejected.insert(id, false);
            } else {
                let mut record = grant(0, SignerKey([1; 32]), 0, true);
                record.slot.id = id;
                rights.records.insert(id, record);
            }
        }
        assert!(!rights.fits_next(0));
        assert_eq!(rights.records.len() + rights.rejected.len(), MAX_ROOTS);
    }
    #[test]
    fn membership_table() {
        let mut r = Rights::default();
        let me = SignerKey([1; 32]);
        let peer = SignerKey([2; 32]);
        let id = OpId([2; 32]);
        r.records.insert(OpId([1; 32]), grant(1, me, 0, false));
        assert_eq!(r.trust(peer, &[], Some(1)), Trust::Stranger);
        let g = grant(2, peer, 5, false);
        assert_eq!(r.trust(peer, &[(id, g.kind)], Some(1)), Trust::All);
        r.rejected.insert(id, false);
        assert_eq!(r.trust(peer, &[(id, g.kind)], Some(1)), Trust::Stranger);
        r.rejected.clear();
        r.records.insert(id, g);
        assert_eq!(r.verdict(me, peer, Some(4)), Verdict::NoPeerGrant);
        r.records.get_mut(&id).unwrap().admitted = true;
        for (t, yes) in [(Some(5), false), (None, false), (Some(4), true)] {
            assert_eq!(r.verdict(me, peer, t) == Verdict::Yes, yes);
        }
        let mut proposal = grant(9, peer, 0, true);
        proposal.kind = Kind::Grant {
            key: peer,
            main: false,
            end: 0,
        };
        r.records.insert(proposal.slot.id, proposal);
        assert_eq!(r.verdict(me, peer, None), Verdict::NoPeerGrant);
        r.pending.bytes = RESERVE;
        assert_eq!(r.verdict(me, peer, Some(4)), Verdict::Full);
        r.pending.bytes = 0;
        r.revoked.insert(id);
        assert_eq!(r.trust(peer, &[], Some(1)), Trust::Former);
        let mut rev = grant(3, peer, 0, false);
        rev.kind = Kind::Revoke(id);
        rev.past.push(id);
        r.records.insert(rev.slot.id, rev);
        assert_eq!(
            r.offer(peer, Trust::Former)
                .iter()
                .map(|s| s.id)
                .collect::<Vec<_>>(),
            [OpId([3; 32]), id]
        );
        assert!(r.offer(peer, Trust::Stranger).is_empty());
        for i in 4..=240 {
            r.records
                .insert(OpId([i; 32]), grant(i, me, i as u64, true));
        }
        let own = r.own(me, Some(1));
        assert_eq!(own.len(), 163);
        assert_eq!(own[0].id, OpId([1; 32]));
        assert_eq!(own[1].id, OpId([240; 32]));
    }
}
