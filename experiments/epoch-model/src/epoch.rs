//! C1, C2 and the unsealed Main alternative. Seal evidence is checked on each peer.
//! Preconditions are modeled after copy, dependency and version checks.
use crate::{
    delivery::{Replica, State},
    replay::Hot,
    *,
};
use Kind::*;

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rule {
    #[default]
    Unsealed,
    Dual,
    Ledger,
    Main,
    // Manual guards the entrance before interpreting positions. Its
    // decision is installed from the agreed inventory, never as a frame.
    Manual,
    Promise,
}
#[derive(Default, Debug, Clone, Copy, PartialEq, Eq)]
pub struct Epoch {
    pub last: Option<Id>,
    pub cut: Set,
    pub horizon: Set,
    pub stable: Set,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fault {
    None,
    NoReplay,
    NoLedger,
    NoVotes,
    NoOwner,
    NoAnchor,
    NoClosure,
    WrongHeads,
    SkipEvidence,
    Reopen,
    ApplyLate,
    NoLag,
    DropRestorable,
    NoPasts,
    RevocationsOnly,
}
pub const ARCHIVIST: u8 = 7;

pub fn eligible(h: &Hot, f: Set, rule: Rule, fault: Fault) -> Set {
    if matches!(rule, Rule::Unsealed | Rule::Manual | Rule::Promise) || fault == Fault::ApplyLate {
        return h.all;
    }
    if rule == Rule::Main {
        let revoked = h.revoked(h.all);
        let witnesses = select(h.all, |i| {
            let op = h.rows[&i].op;
            if fault == Fault::RevocationsOnly {
                return matches!(op.kind, Revoke(_));
            }
            op.signer == 0 || op.grant.is_none_or(|g| revoked & bit(g) == 0)
        });
        return if fault == Fault::NoPasts {
            witnesses
        } else {
            h.close(witnesses)
        };
    }
    let mut ok = f;
    for i in ids(h.all & !f) {
        let r = &h.rows[&i];
        let o = r.op;
        if (fault != Fault::NoLedger && f & !r.ledger != 0)
            || (fault != Fault::NoClosure && o.deps() & !ok != 0)
        {
            continue;
        }
        if rule == Rule::Dual
            && o.dag != Dag::Repo
            && fault != Fault::NoReplay
            && h.in_dag(h.project(f, o.proposal), o.dag) & !r.replay != 0
        {
            continue;
        }
        if rule == Rule::Dual
            && let Anchor(heads, None) = o.kind
            && f & !h.close(heads) != 0
        {
            continue;
        }
        ok |= bit(i);
    }
    ok
}

impl Epoch {
    // Before the first fork is found the stored seals form a chain.
    // Derive the preceding seal from the incoming op, even on a peer
    // that has already reclaimed a later descendant.
    pub fn preceding(h: &Hot, past: Set) -> Self {
        let mut e = Self::default();
        for j in ids(past) {
            if let Seal { cut, horizon } = h.rows[&j].op.kind {
                e = Self {
                    last: Some(j),
                    cut,
                    horizon,
                    stable: e.horizon,
                }
            }
        }
        e
    }
    pub fn advance(self, h: &Hot, i: Id, rule: Rule, fault: Fault) -> Result<Self, Error> {
        let o = h.rows[&i].op;
        let Seal { cut, horizon } = o.kind else {
            return Err(Error::Structure);
        };
        let deps = o.deps();
        if (fault != Fault::NoOwner && o.signer != 0) || !matches!(rule, Rule::Dual | Rule::Ledger)
        {
            return Err(Error::Unauthorized);
        }
        if cut & !h.rows[&i].ledger != 0
            || h.close(cut) != cut
            || self.cut & !cut != 0
            || self.last.is_some_and(|p| cut & bit(p) == 0)
            || self.horizon & !horizon != 0
            || horizon & !cut != 0
            || h.close(horizon) != horizon
        {
            return Err(Error::Structure);
        }
        if fault != Fault::Reopen && cut & !eligible(h, self.cut, rule, Fault::None) != 0 {
            return Err(Error::Structure);
        }
        if fault != Fault::SkipEvidence && eligible(h, cut, rule, Fault::None) & bit(i) == 0 {
            return Err(Error::Dependency);
        }
        let heads = h.heads(cut);
        let mut anchor = false;
        let mut receipt = false;
        let mut votes = 0;
        for d in ids(deps) {
            let row = &h.rows[&d];
            match row.op.kind {
                Anchor(f, None) if f == heads && !row.op.proposal => anchor = true,
                Barrier
                    if row.op.deps() == heads
                        || (fault == Fault::WrongHeads && row.ledger == cut) =>
                {
                    votes |= bit(row.op.signer as Id);
                }
                Receipt if row.op.signer == ARCHIVIST && cut & !row.ledger == 0 => receipt = true,
                _ => (),
            }
        }
        if rule == Rule::Ledger {
            votes = o.votes;
            // A single anchor in the DAG. Everything else is detached.
            if deps.count_ones() != 1 || h.rows[&ids(deps).next().unwrap()].ledger != cut {
                return Err(Error::Structure);
            }
        }
        if (!anchor && fault != Fault::NoAnchor)
            || (rule == Rule::Dual && !receipt)
            || (fault != Fault::NoVotes && votes != h.members(cut))
        {
            return Err(Error::Structure);
        }
        Ok(Self {
            cut,
            horizon,
            last: Some(i),
            stable: self.horizon,
        })
    }
}

impl Replica {
    pub fn classify(&mut self) {
        let Some(h) = &self.hot else { return };
        let ok = eligible(h, self.epoch.cut, self.rule, self.fault);
        for i in ids(h.all) {
            self.states.insert(
                i,
                if ok & bit(i) != 0 {
                    State::Applied
                } else {
                    State::Late
                },
            );
        }
    }
    pub fn snapshot(&self, pins: Set) -> Hot {
        let mut h = self.hot.clone().unwrap();
        assert!(self.epoch.last.is_some());
        let cut = self.epoch.cut;
        // A branch can hide an undo or carry an old one into MAIN.
        // Give up the scalar optimization in its presence.
        if self.rule == Rule::Ledger || h.rows.values().any(|r| r.op.proposal) {
            return h;
        }
        let live = self.with(|s| s == State::Applied);
        let obs = h.observe(live, 0);
        let stable = if self.fault == Fault::NoLag {
            self.epoch.horizon
        } else {
            self.epoch.stable
        };
        let frozen = h.view(cut);
        for c in &mut h.order {
            let id = c.id;
            if bit(id.0) & (pins | !cut) != 0
                || obs
                    .anchors
                    .values()
                    .chain([&obs.main])
                    .any(|v| v.text.iter().any(|x| x.0 == id))
            {
                continue;
            }
            let deleted = ids(stable)
                .any(|i| h.rows[&i].targets.contains(&id) && !frozen.undone.contains_key(&i));
            let hidden = stable & bit(id.0) != 0 && (deleted || frozen.undone.contains_key(&id.0));
            if hidden || self.fault == Fault::DropRestorable {
                c.value = None
            }
        }
        h
    }
    // The physical batch gate and recovery are explored in durable.rs.
    // This is their successful refinement on real model rows.
    pub fn compact(&mut self, pins: Set) -> bool {
        let cut = self.epoch.cut;
        if self.fork != 0 || matches!(self.rule, Rule::Manual | Rule::Promise) {
            return false;
        }
        let remove = select(cut, |i| {
            self.local
                .get(&i)
                .is_some_and(|f| !matches!(f.op.kind, Seal { .. }))
        });
        if self.epoch.last.is_none() || !self.receipted(remove) {
            return false;
        }
        let expected = self.read().unwrap();
        let h = self.snapshot(pins);
        if h.observe(self.with(|s| s == State::Applied), expected.waiting) != expected {
            return false;
        }
        self.hot = Some(h);
        self.local.retain(|i, _| bit(*i) & remove == 0);
        true
    }
}
