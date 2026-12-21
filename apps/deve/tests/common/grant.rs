//! The same root-signed grant for worker tests and the socket host.
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, Op, Payload,
    ProposalScope, RepoId, SignerKey, Target,
};

pub const AUTHOR: ActorId = ActorId([3; 32]);

pub fn grant(repo: RepoId, host_key: SignerKey, id: u8, parents: Frontier) -> Vec<u8> {
    signed(&grant_op(repo, host_key, id, parents))
}

pub fn grant_op(repo: RepoId, host_key: SignerKey, id: u8, parents: Frontier) -> Op {
    Op {
        rules: deve_ledger::RULES_V1,
        repo,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: deve_ledger::public_key(&[9; 32]),
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId([id; 16]),
        parents,
        auth_deps: Frontier::root(),
        payload: Payload::Grant(Grant {
            grantee: host_key,
            authors: vec![AuthorEntry {
                actor: AUTHOR,
                kind: ActorKind::Person,
                label: "Alice".into(),
            }],
            main: true,
            proposals: ProposalScope::Any,
            caps: Caps(Caps::ALL_V1),
            lease_term: 0,
            enrolment: None,
            label: "device".into(),
        }),
    }
}

pub fn signed(op: &Op) -> Vec<u8> {
    let body = deve_ledger::encode(op);
    deve_ledger::encode_frame(&body, &deve_ledger::sign_op(&[9; 32], &body))
}
