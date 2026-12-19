//! The author's binding ignores scope, capability and lease. Grant selection
//! uses the same admitted grant rows but applies all three constraints.

use super::{Context, GrantAtCut};
use deve_ledger::store::{
    Result, StoreError,
    codec::{Candidate, SigningReason},
};
use deve_model::{ActorId, BranchId, Frontier, Grant, OpId, ProposalScope, code::Code};

pub(super) fn bound(grants: &[GrantAtCut], author: ActorId) -> bool {
    let mut authors = grants
        .iter()
        .filter(|g| g.revocations.is_empty())
        .flat_map(|g| g.grant.authors.iter().map(|entry| entry.actor));
    authors.next() == Some(author) && authors.all(|a| a == author)
}

fn covers(grant: &Grant, branch: BranchId) -> bool {
    if branch == BranchId::MAIN {
        grant.main
    } else {
        match &grant.proposals {
            ProposalScope::None => false,
            ProposalScope::Any => true,
            ProposalScope::List(branches) => branches.contains(&branch),
        }
    }
}

pub(super) enum Selection {
    Grant(OpId),
    ClockUnavailable,
    Refused(Code, SigningReason, Vec<Candidate>),
}

impl Context<'_, '_, '_> {
    pub(super) fn select(&self, branch: BranchId, capability: u16) -> Result<Selection> {
        let near = self.grants.iter().filter(|g| {
            g.grant
                .authors
                .iter()
                .any(|a| a.actor == self.session.author)
                && covers(&g.grant, branch)
                && g.grant.caps.contains(capability)
        });
        let mut missing_clock = false;
        let mut revoked = false;
        let eligible: Frontier = near
            .clone()
            .filter_map(|g| {
                if !g.revocations.is_empty() {
                    revoked = true;
                    return None;
                }
                let term = g.grant.lease_term;
                if term != 0 {
                    let Some(now) = self.session.now else {
                        missing_clock = true;
                        return None;
                    };
                    if now / 1000 >= term {
                        return None;
                    }
                }
                Some(g.id)
            })
            .collect();
        if !eligible.is_empty() {
            let maximal = self
                .cut
                .maximal_l(&eligible)?
                .ok_or(StoreError::StoreCorrupt("missing grant"))?;
            let id = maximal
                .iter()
                .next()
                .copied()
                .ok_or(StoreError::StoreCorrupt("empty grant maxima"))?;
            return Ok(Selection::Grant(id));
        }
        if missing_clock {
            return Ok(Selection::ClockUnavailable);
        }
        let mut candidates: Vec<_> = near
            .map(|g| Candidate {
                grant: g.id,
                expires_at: (g.grant.lease_term != 0).then_some(g.grant.lease_term),
                revocations: g.revocations.clone(),
            })
            .collect();
        candidates.sort_unstable_by_key(|c| c.grant);
        let (code, reason) = if revoked {
            (Code::SigningRefusedRevoked, SigningReason::Revoked)
        } else if candidates.is_empty() {
            (Code::SigningRefusedNoGrant, SigningReason::NoGrant)
        } else {
            (
                Code::SigningRefusedLeaseExpired,
                SigningReason::LeaseExpired,
            )
        };
        Ok(Selection::Refused(code, reason, candidates))
    }
}
