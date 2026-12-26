//! Owner-built grants and revocations at one governance cut (S2 §6.2).

pub mod batch;
use crate::{
    identity_store::{CutError, Entry, IdentityStore, SeamError},
    root_signer::{CheckedBody, RootSignError, RootSigner},
};
use deve_ledger::store::{
    codec::{Detail, RequestKey},
    identity::{Cut, Grants},
};
use deve_model::{
    Frontier, Grant, IntentId, OpId, RepoId, Revocation, RevocationReason, SignerKey,
    request::RequestError,
};

/// S2 §4.3 counts bytes of the entire canonical request.
pub const REQUEST_LIMIT: u64 = 16 * 1024 * 1024;

/// Unsigned owner input retained when the chosen cut does not fit G9.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GovernanceAction {
    /// Grant the specified rights.
    Grant(Grant),
    /// Revoke one grant.
    RevokeGrant(OpId, RevocationReason),
    /// Revoke every live grant of this device at the cut.
    RevokeDevice(SignerKey, RevocationReason),
}

/// A recoverable local refusal. No submission takes place while building an entry.
#[derive(Debug, thiserror::Error)]
pub enum EntryError {
    /// G9 refused the operation. The exact unsigned input is available for a draft.
    #[error("BaseNotRepresentable")]
    BaseNotRepresentable(Box<Draft>),
    /// No grant with this ID is admitted at the selected cut.
    #[error("NotAGrantAtCut")]
    NotAGrantAtCut,
    /// The entry exceeds the canonical request budget.
    #[error("RevocationTooLarge ({bytes} bytes, limit {limit}, {grants} grants)")]
    RevocationTooLarge {
        /// Exact whole-request size.
        bytes: u64,
        /// Configured request bound.
        limit: u64,
        /// Grant count.
        grants: usize,
    },
    /// The key and the store belong to different repositories.
    #[error("RepositoryMismatch")]
    RepositoryMismatch,
    /// Only init creates a grant at a cut with no governance operation.
    #[error("a grant requires an admitted governance head")]
    NoGovernanceHead,
    /// Typed signature construction failed.
    #[error(transparent)]
    Sign(#[from] RootSignError),
    /// The cut could not be read.
    #[error(transparent)]
    Read(#[from] CutError),
    /// The store could not answer.
    #[error(transparent)]
    Store(#[from] SeamError),
    /// Invalid request structure.
    #[error(transparent)]
    Request(#[from] RequestError),
    /// The supplied action record disagrees with the current invocation or its frozen batch.
    #[error("JournalCorrupt")]
    JournalCorrupt,
    /// The OS did not supply a request ID.
    #[error("could not generate a request ID")]
    Random,
}

/// G9 refusal with the cut, command intent, target, and 0x0011 detail.
#[derive(Debug)]
pub struct Draft {
    /// Requested cut; at tip the exact governance parents are also retained.
    pub cut: Cut,
    /// The frozen governance heads.
    pub heads: Frontier,
    /// Owner's action ID.
    pub intent: IntentId,
    /// All payload inputs.
    pub action: GovernanceAction,
    /// S1 tag 0x0011 fields.
    pub detail: Detail,
}

fn signing_error(
    error: RootSignError,
    cut: &Cut,
    heads: &Frontier,
    intent: IntentId,
    action: impl FnOnce() -> GovernanceAction,
) -> EntryError {
    match error {
        RootSignError::BaseNotRepresentable(detail) => {
            EntryError::BaseNotRepresentable(Box::new(Draft {
                cut: cut.clone(),
                heads: heads.clone(),
                intent,
                action: action(),
                detail: *detail,
            }))
        }
        other => other.into(),
    }
}
fn check_repo(signer: &RootSigner<'_>, store: &impl IdentityStore) -> Result<(), EntryError> {
    if store.repo() != signer.repo() {
        return Err(EntryError::RepositoryMismatch);
    }
    Ok(())
}

/// Build one grant under the governance heads of the chosen cut.
pub fn grant(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    key: RequestKey,
    at: &Cut,
    intent: IntentId,
    grant: Grant,
) -> Result<Entry, EntryError> {
    check_repo(signer, store)?;
    let heads = store.cut(at, Grants::None)?.heads;
    if heads.is_empty() {
        return Err(EntryError::NoGovernanceHead);
    }
    let frame = signer
        .grant(intent, heads.clone(), Frontier::root(), grant.clone())
        .map_err(|e| signing_error(e, at, &heads, intent, || GovernanceAction::Grant(grant)))?;
    Ok(Entry::new(store.repo(), key, vec![frame])?)
}

/// Build one revocation only if the named op is a grant admitted at this cut.
pub fn revoke_grant(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    key: RequestKey,
    at: &Cut,
    intent: IntentId,
    revoke: Revocation,
) -> Result<Entry, EntryError> {
    check_repo(signer, store)?;
    let facts = store.cut(at, Grants::One(revoke.grant))?;
    if facts.grants.is_empty() {
        return Err(EntryError::NotAGrantAtCut);
    }
    let frame = signer
        .revoke(intent, facts.heads.clone(), Frontier::root(), revoke)
        .map_err(|e| {
            signing_error(e, at, &facts.heads, intent, || {
                GovernanceAction::RevokeGrant(revoke.grant, revoke.reason)
            })
        })?;
    Ok(Entry::new(store.repo(), key, vec![frame])?)
}

/// One device revocation's caller-supplied fields.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DeviceRevocation {
    /// Fixed starting cut, or tip at action creation.
    pub cut: Cut,
    /// One intent for the entire chain.
    pub intent: IntentId,
    /// Target device.
    pub device: SignerKey,
    /// Reason on every revocation.
    pub reason: RevocationReason,
}

/// An atomic device revocation with the original grant IDs retained for the final check.
#[derive(Debug)]
pub struct DevicePlan {
    /// A single frozen request, absent when the cut had no live grants.
    pub entry: Option<Entry>,
    /// The governance heads of the cut.
    pub heads: Frontier,
    /// The live grants of the device at the cut, in ID order.
    pub grants: Vec<OpId>,
    repo: RepoId,
    device: SignerKey,
}
impl DevicePlan {
    /// Read a fresh tip and list live grants issued outside the original cut.
    pub fn final_check(&self, store: &impl IdentityStore) -> Result<Vec<OpId>, EntryError> {
        if store.repo() != self.repo {
            return Err(EntryError::RepositoryMismatch);
        }
        outside(store, self.device, &self.grants)
    }
}

/// The live grants of a device at a fresh tip that are none of `covered`, which is sorted.
pub fn outside(
    store: &impl IdentityStore,
    device: SignerKey,
    covered: &[OpId],
) -> Result<Vec<OpId>, EntryError> {
    let live = store.cut(&Cut::Tip, Grants::Key(device))?.grants;
    Ok(live
        .into_iter()
        .filter(|g| g.revocations.is_empty() && covered.binary_search(&g.id).is_err())
        .map(|g| g.id)
        .collect())
}

/// Build the whole chain or refuse. An empty plan needs no submission.
pub fn revoke_device(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    key: RequestKey,
    action: &DeviceRevocation,
) -> Result<DevicePlan, EntryError> {
    atomic(store, signer, key, action, REQUEST_LIMIT)
}

pub(crate) fn atomic(
    store: &impl IdentityStore,
    signer: &RootSigner<'_>,
    key: RequestKey,
    action: &DeviceRevocation,
    limit: u64,
) -> Result<DevicePlan, EntryError> {
    check_repo(signer, store)?;
    let facts = store.cut(&action.cut, Grants::Key(action.device))?;
    let ids: Vec<_> = facts
        .grants
        .iter()
        .filter(|g| g.revocations.is_empty())
        .map(|g| g.id)
        .collect();
    let entry = if ids.is_empty() {
        None
    } else {
        let chain = Chain {
            signer,
            action,
            heads: &facts.heads,
        };
        let mut tail = None;
        let mut bytes = REQUEST_HEADER_LEN;
        let mut bodies = Vec::new();
        for &grant in &ids {
            let body = chain.body(tail, grant)?;
            tail = Some(body.id);
            bytes += 4 + body.frame_len() as u64;
            // Continue measuring after overflow to report the full size.
            if bytes <= limit {
                bodies.push(body);
            }
        }
        require_size(bytes, limit, ids.len())?;
        let frames = bodies.into_iter().map(CheckedBody::sign).collect();
        Some(Entry::new(store.repo(), key, frames)?)
    };
    Ok(DevicePlan {
        entry,
        heads: facts.heads,
        grants: ids,
        repo: store.repo(),
        device: action.device,
    })
}

pub(crate) fn check_size(entry: &Entry, limit: u64) -> Result<(), EntryError> {
    require_size(entry.encoded_len(), limit, entry.frames().len())
}

fn require_size(bytes: u64, limit: u64, grants: usize) -> Result<(), EntryError> {
    if bytes > limit {
        return Err(EntryError::RevocationTooLarge {
            bytes,
            limit,
            grants,
        });
    }
    Ok(())
}

struct Chain<'a> {
    signer: &'a RootSigner<'a>,
    action: &'a DeviceRevocation,
    heads: &'a Frontier,
}

const REQUEST_HEADER_LEN: u64 = 39; // version, repo, form, occurrence count

impl<'a> Chain<'a> {
    fn body(&self, tail: Option<OpId>, grant: OpId) -> Result<CheckedBody<'a>, EntryError> {
        let parents = tail.map_or_else(|| self.heads.clone(), |id| Frontier::from([id]));
        self.signer
            .revocation_body(
                self.action.intent,
                parents,
                Revocation {
                    grant,
                    reason: self.action.reason,
                },
            )
            .map_err(|e| {
                signing_error(e, &self.action.cut, self.heads, self.action.intent, || {
                    GovernanceAction::RevokeDevice(self.action.device, self.action.reason)
                })
            })
    }

    // In a batch, measure the checked body before signing it. In particular
    // looking ahead one grant must never sign an unsent occurrence.
    fn frames(
        &self,
        grants: &[OpId],
        start: Option<OpId>,
        limit: Option<u64>,
    ) -> Result<Vec<Vec<u8>>, EntryError> {
        let mut tail = start;
        let mut frames = Vec::new();
        let mut bytes = REQUEST_HEADER_LEN;
        for &grant in grants {
            let body = self.body(tail, grant)?;
            bytes += 4 + body.frame_len() as u64;
            if let Some(bound) = limit
                && bytes > bound
            {
                if frames.is_empty() {
                    return Err(EntryError::RevocationTooLarge {
                        bytes,
                        limit: bound,
                        grants: 1,
                    });
                }
                break;
            }
            tail = Some(body.id);
            frames.push(body.sign());
        }
        Ok(frames)
    }
}
