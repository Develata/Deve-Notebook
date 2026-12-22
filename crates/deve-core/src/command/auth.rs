//! Grant selection at the writer's cut: scope, capability, revocations, lease.
//! The author it selects for was bound when the session opened.

use super::{Context, Decision, refuse};
use deve_ledger::store::{
    Prepared, Result, StoreError,
    codec::{Candidate, Detail, SigningReason},
    identity::GrantAtCut,
};
use deve_model::{BranchId, Frontier, Grant, OpId, ProposalScope, code::Code};
use std::ops::ControlFlow::{self, Break, Continue};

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

pub(super) type Selection = ControlFlow<Decision<'static>, OpId>;

impl Context<'_, '_, '_> {
    pub(super) fn signing(&self, branch: BranchId, capability: u16) -> Result<Selection> {
        #[cfg(feature = "testkit")]
        let _authorization = crate::Point::AuthorizationBegin.enter();
        self.select(
            &self.cut.grants(self.call.session.key)?,
            branch,
            Some(capability),
        )
    }

    /// An alias requires branch coverage alone. Its two checks share one
    /// candidate read and the same clock sample.
    pub(super) fn select(
        &self,
        grants: &[GrantAtCut],
        branch: BranchId,
        capability: Option<u16>,
    ) -> Result<Selection> {
        let near = grants.iter().filter(|g| {
            g.grant.authors.iter().any(|a| a.actor == self.call.author)
                && covers(&g.grant, branch)
                && capability.is_none_or(|caps| g.grant.caps.contains(caps))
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
                    let Some(now) = self.call.now else {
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
            let maximal = if eligible.len() == 1 {
                eligible
            } else {
                self.cut
                    .maximal_l(&eligible)?
                    .ok_or(StoreError::StoreCorrupt("missing grant"))?
            };
            let id = maximal
                .iter()
                .next()
                .copied()
                .ok_or(StoreError::StoreCorrupt("empty grant maxima"))?;
            return Ok(Continue(id));
        }
        if missing_clock {
            return Ok(Break(Prepared::Unrecorded(Code::ClockUnavailable)));
        }
        let mut candidates: Vec<_> = near
            .map(|g| Candidate {
                grant: g.id,
                expires_at: (g.grant.lease_term != 0).then_some(g.grant.lease_term),
                revocations: g.revocations.clone(),
            })
            .collect();
        candidates.sort_unstable_by_key(|c| c.grant);
        let reason = if revoked {
            SigningReason::Revoked
        } else if candidates.is_empty() {
            SigningReason::NoGrant
        } else {
            SigningReason::LeaseExpired
        };
        let code = match (capability, reason) {
            (None, SigningReason::Revoked) => Code::AliasNotAuthorizedRevoked,
            (None, SigningReason::LeaseExpired) => Code::AliasNotAuthorizedLeaseExpired,
            (None, SigningReason::NoGrant) => Code::AliasNotAuthorizedNoGrant,
            (Some(_), SigningReason::Revoked) => Code::SigningRefusedRevoked,
            (Some(_), SigningReason::LeaseExpired) => Code::SigningRefusedLeaseExpired,
            (Some(_), SigningReason::NoGrant) => Code::SigningRefusedNoGrant,
        };
        Ok(Break(refuse(
            code,
            Detail::SigningRefused { reason, candidates },
        )))
    }
}
