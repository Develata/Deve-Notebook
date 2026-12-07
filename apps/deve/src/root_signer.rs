//! Command-scoped owner signing of typed governance operations.
use crate::root_payload::RootPayload;
use deve_ledger::{
    Error, MAX_BODY_LEN, RULES_V1, check_binding, check_static, decode_body, encode, encode_frame,
    op_id, sign_op, store::codec::Detail,
};
use deve_model::{
    ActorId, BranchId, Frontier, Grant, IntentId, Op, OpId, Payload, RepoId, Revocation, Target,
};

/// Owner key borrowed from one decrypted, zeroizing payload.
pub struct RootSigner<'a>(&'a RootPayload);

/// Why the signer refused a typed operation before signing.
#[derive(Debug, thiserror::Error)]
pub enum RootSignError {
    /// Static, binding or decoder failure.
    #[error(transparent)]
    Invalid(#[from] Error),
    /// G9 refusal carrying the 0x0011 detail.
    #[error("BaseNotRepresentable")]
    BaseNotRepresentable(Box<Detail>),
    /// Re-encoding would change a field of the typed input.
    #[error("root operation did not round-trip")]
    RoundTrip,
}

/// Frozen body and its canonical ID before signing (batch sizing needs the exact body).
pub(crate) struct CheckedBody<'a> {
    pub id: OpId,
    bytes: Vec<u8>,
    root: &'a RootPayload,
}

impl CheckedBody<'_> {
    pub(crate) fn frame_len(&self) -> usize {
        4 + self.bytes.len() + 64
    }
    pub(crate) fn sign(self) -> Vec<u8> {
        #[cfg(test)]
        crate::test_support::root_signature();
        encode_frame(&self.bytes, &sign_op(self.root.seed(), &self.bytes))
    }
}

impl<'a> RootSigner<'a> {
    /// Borrow the root for this command.
    pub fn new(payload: &'a RootPayload) -> Self {
        Self(payload)
    }
    /// Bound repository.
    pub fn repo(&self) -> RepoId {
        self.0.repo_id()
    }
    /// Sign a typed grant with its envelope dependencies.
    pub fn grant(
        &self,
        intent: IntentId,
        parents: Frontier,
        auth_deps: Frontier,
        grant: Grant,
    ) -> Result<Vec<u8>, RootSignError> {
        let body = self.checked(intent, parents, auth_deps, Payload::Grant(grant))?;
        Ok(body.sign())
    }
    /// Sign a typed revocation with its envelope dependencies.
    pub fn revoke(
        &self,
        intent: IntentId,
        parents: Frontier,
        auth_deps: Frontier,
        revoke: Revocation,
    ) -> Result<Vec<u8>, RootSignError> {
        let body = self.checked(intent, parents, auth_deps, Payload::Revocation(revoke))?;
        Ok(body.sign())
    }

    pub(crate) fn revocation_body(
        &self,
        intent: IntentId,
        parents: Frontier,
        revoke: Revocation,
    ) -> Result<CheckedBody<'a>, RootSignError> {
        self.checked(
            intent,
            parents,
            Frontier::root(),
            Payload::Revocation(revoke),
        )
    }

    fn checked(
        &self,
        intent: IntentId,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Result<CheckedBody<'a>, RootSignError> {
        let op = Op {
            rules: RULES_V1,
            repo: self.repo(),
            target: Target::Repository,
            branch: BranchId::MAIN,
            signer: self.0.public_key(),
            author: ActorId::ROOT,
            grant: None,
            intent,
            parents,
            auth_deps,
            payload,
        };
        let body = encode(&op);
        let id = op_id(&body);
        check_static(&op, id)?;
        check_binding(&op, &self.repo(), &self.0.public_key())?;
        if body.len() > MAX_BODY_LEN {
            return Err(RootSignError::BaseNotRepresentable(Box::new(
                Detail::BaseNotRepresentable {
                    dag: Target::Repository,
                    exact_parent_count: op.parents.len() as u64,
                    required_bytes: body.len() as u64,
                    limit: MAX_BODY_LEN as u64,
                },
            )));
        }
        if decode_body(&body)?.op != op {
            return Err(RootSignError::RoundTrip);
        }
        Ok(CheckedBody {
            id,
            bytes: body,
            root: self.0,
        })
    }
}
