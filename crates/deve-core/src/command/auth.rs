//! Grant selection at the writer's cut: scope, capability, revocations, lease.
//! The author it selects for was bound when the session opened.

use super::{Context, Decision, refuse};
use deve_ledger::store::{
    CommandCut, Prepared, Result, StoreError,
    codec::{Candidate, Detail, SigningReason},
    identity::GrantAtCut,
};
use deve_model::{
    ActorId, ActorKind, BranchId, Caps, Frontier, Grant, OpId, ProposalScope, SignerKey, code::Code,
};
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
        let revoked = match choose(self.cut, near.clone(), self.call.now)? {
            Choice::Grant(id) => return Ok(Continue(id)),
            Choice::Clock => return Ok(Break(Prepared::Unrecorded(Code::ClockUnavailable))),
            Choice::Refused { revoked } => revoked,
        };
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

enum Choice {
    Grant(OpId),
    Clock,
    Refused { revoked: bool },
}

// S2 §2.6. A different scope test must not mean a different clock,
// revocation or maximality rule for the external editor.
fn choose<'a>(
    cut: &CommandCut<'_>,
    near: impl Iterator<Item = &'a GrantAtCut>,
    now: Option<u64>,
) -> Result<Choice> {
    let mut missing_clock = false;
    let mut revoked = false;
    let eligible: Frontier = near
        .filter_map(|g| {
            if !g.revocations.is_empty() {
                revoked = true;
                return None;
            }
            let term = g.grant.lease_term;
            if term != 0 {
                let Some(now) = now else {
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
            cut.maximal_l(&eligible)?
                .ok_or(StoreError::StoreCorrupt("missing grant"))?
        };
        let id = maximal
            .iter()
            .next()
            .copied()
            .ok_or(StoreError::StoreCorrupt("empty grant maxima"))?;
        return Ok(Choice::Grant(id));
    }
    if missing_clock {
        return Ok(Choice::Clock);
    }

    Ok(Choice::Refused { revoked })
}

pub(crate) fn folder_author(
    cut: &CommandCut<'_>,
    key: SignerKey,
    author: Option<ActorId>,
    now: Option<u64>,
) -> Result<std::result::Result<(ActorId, OpId), Code>> {
    let grants = cut.grants(key)?;
    let editor = |g: &GrantAtCut| {
        g.grant
            .authors
            .iter()
            .find(|a| a.kind == ActorKind::ExternalEditor && author.is_none_or(|id| a.actor == id))
            .map(|a| a.actor)
    };
    let candidates = grants.iter().filter(|g| {
        g.grant.main
            && g.grant.proposals == ProposalScope::Any
            && g.grant.caps.contains(Caps::TEXT | Caps::TREE)
            && editor(g).is_some()
    });
    Ok(match choose(cut, candidates, now)? {
        Choice::Grant(id) => {
            let actor = grants
                .iter()
                .find(|g| g.id == id)
                .and_then(editor)
                .ok_or(StoreError::StoreCorrupt("missing external editor"))?;
            Ok((actor, id))
        }
        Choice::Clock => Err(Code::ClockUnavailable),
        Choice::Refused { .. } => Err(Code::FolderAuthorMissing),
    })
}
