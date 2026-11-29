//! Deterministic identities and signed ops for B6: the repository
//! descriptor, device keys and actors, all derived from one seed, and
//! [`sign`], which encodes, hashes and signs an [`Op`] with `deve-ledger`'s
//! public codec (§A.3, §A.4 of `docs/work/1b-b5.md`).

use super::rng::Rng;
use deve_ledger::{Descriptor, encode, encode_frame, op_id, public_key, repo_id, sign_op};
use deve_model::{
    ActorId, BranchId, DocId, Frontier, Grant, IntentId, Op, OpId, Payload, RepoId, Revocation,
    RevocationReason, SignerKey, Target,
};

/// The repository: its root key seed and its pinned descriptor.
#[derive(Clone, Debug)]
pub struct Repo {
    /// The root key's Ed25519 seed.
    pub root_seed: [u8; 32],
    /// The descriptor `(root_key, nonce)` (§B.2).
    pub descriptor: Descriptor,
    /// `RepoId = SHA-256(TAG_REPO ‖ root_key ‖ nonce)`.
    pub id: RepoId,
}

impl Repo {
    /// The repository of `seed`.
    pub fn from_seed(seed: u64) -> Self {
        let mut r = Rng::derive(seed, "repo");
        let root_seed: [u8; 32] = r.bytes();
        let nonce: [u8; 16] = r.bytes();
        let descriptor = Descriptor {
            root_key: public_key(&root_seed),
            nonce,
        };
        Self {
            root_seed,
            id: repo_id(&descriptor.root_key, &nonce),
            descriptor,
        }
    }

    /// The root key.
    pub fn root_key(&self) -> SignerKey {
        self.descriptor.root_key
    }
}

/// A device: an Ed25519 seed and its public key.
#[derive(Clone, Debug)]
pub struct Device {
    /// The Ed25519 seed.
    pub seed: [u8; 32],
    /// Its public key, the `signer` of its ops.
    pub key: SignerKey,
}

/// The device of `label` under `seed`.
pub fn device(seed: u64, label: &str) -> Device {
    let s: [u8; 32] = Rng::derive(seed, &format!("device:{label}")).bytes();
    Device {
        seed: s,
        key: public_key(&s),
    }
}

/// The actor of `label` under `seed`. Never `ActorId::ROOT` (all zero):
/// that would need 32 zero bytes from SplitMix64, which the assertion
/// rules out for the seeds in use.
pub fn actor(seed: u64, label: &str) -> ActorId {
    let a = ActorId(Rng::derive(seed, &format!("actor:{label}")).bytes());
    assert_ne!(a, ActorId::ROOT, "a derived actor hit ActorId::ROOT");
    a
}

/// An intent ID drawn from `rng`.
pub fn intent(rng: &mut Rng) -> IntentId {
    IntentId(rng.bytes())
}

/// A signed op: its `OpId`, its frame (`u32 body_len ‖ body ‖ signature`)
/// and the op itself.
#[derive(Clone, Debug)]
pub struct Signed {
    /// `SHA-256(TAG_OP_ID ‖ body)`.
    pub id: OpId,
    /// The frame.
    pub frame: Vec<u8>,
    /// The op.
    pub op: Op,
}

/// Encodes `op`, computes its `OpId` and signs it with `seed`.
pub fn sign(op: Op, seed: &[u8; 32]) -> Signed {
    let body = encode(&op);
    let id = op_id(&body);
    let sig = sign_op(seed, &body);
    Signed {
        id,
        frame: encode_frame(&body, &sig),
        op,
    }
}

/// A root-signed `Grant` on the repository DAG with parents `parents`.
pub fn grant_op(repo: &Repo, parents: Frontier, grant: Grant) -> Signed {
    let op = Op {
        rules: 1,
        repo: repo.id,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: repo.root_key(),
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId([0; 16]),
        parents,
        auth_deps: Frontier::root(),
        payload: Payload::Grant(grant),
    };
    sign(op, &repo.root_seed)
}

/// A root-signed `Revocation` of `grant`.
pub fn revocation_op(repo: &Repo, parents: Frontier, auth_deps: Frontier, grant: OpId) -> Signed {
    let op = Op {
        rules: 1,
        repo: repo.id,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: repo.root_key(),
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId([0; 16]),
        parents,
        auth_deps,
        payload: Payload::Revocation(Revocation {
            grant,
            reason: RevocationReason::Revoked,
        }),
    };
    sign(op, &repo.root_seed)
}

/// Who writes an op: the device that signs it, the author it is
/// attributed to, and the grant that authorizes it.
#[derive(Clone, Debug)]
pub struct Writer {
    /// The signing device.
    pub device: Device,
    /// The author.
    pub author: ActorId,
    /// The grant named in the op.
    pub grant: OpId,
}

impl Writer {
    /// A `MAIN` op of this writer on `target`.
    #[allow(clippy::too_many_arguments)]
    pub fn op(
        &self,
        repo: &Repo,
        target: Target,
        intent: IntentId,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Signed {
        let op = Op {
            rules: 1,
            repo: repo.id,
            target,
            branch: BranchId::MAIN,
            signer: self.device.key,
            author: self.author,
            grant: Some(self.grant),
            intent,
            parents,
            auth_deps,
            payload,
        };
        sign(op, &self.device.seed)
    }

    /// A text op on `doc`. Its `auth_deps` name the writer's grant, and the
    /// document's creating move when the op has no parent, so that both are
    /// in its ledger past (§B.3 rule 3, §B.4 step 1) whatever the parents
    /// carry.
    pub fn text(
        &self,
        repo: &Repo,
        doc: DocId,
        intent: IntentId,
        parents: Frontier,
        payload: Payload,
    ) -> Signed {
        let mut deps = vec![self.grant];
        if parents.is_empty() {
            deps.push(OpId(doc.0));
        }
        self.op(
            repo,
            Target::Doc(doc),
            intent,
            parents,
            deps.into_iter().collect(),
            payload,
        )
    }
}
