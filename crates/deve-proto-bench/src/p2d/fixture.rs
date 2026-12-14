//! Deterministic signed fixtures for the anchor and replica measurements.
use crate::spike2::ids::{Signed, sign};
use anyhow::{Result, ensure};
use deve_ledger::store::{DeliveryBudget, Options, Store};
use deve_ledger::{Descriptor, Response, State, public_key, repo_id};
use deve_model::{
    ActorId, ActorKind, Anchor, AuthorEntry, BranchId, Caps, Frontier, Grant, IntentId, NodeId,
    NodeKind, NodeRef, Op, OpId, Payload, ProposalScope, RepoId, Target, TreeMove,
};

const ROOT: [u8; 32] = [71; 32];
const EDITOR: [u8; 32] = [72; 32];
const AUTHOR: ActorId = ActorId([73; 32]);

pub(super) struct Stream {
    pub descriptor: Descriptor,
    pub pin: RepoId,
    editor: deve_model::SignerKey,
    next: u64,
}

impl Stream {
    pub fn new() -> Self {
        let descriptor = Descriptor {
            root_key: public_key(&ROOT),
            nonce: [4; 16],
        };
        let pin = repo_id(&descriptor.root_key, &descriptor.nonce);
        Self {
            descriptor,
            pin,
            editor: public_key(&EDITOR),
            next: 0,
        }
    }

    pub fn op(
        &mut self,
        target: Target,
        grant: Option<OpId>,
        parents: Frontier,
        auth_deps: Frontier,
        payload: Payload,
    ) -> Signed {
        let (signer, author, secret) = if grant.is_some() {
            (self.editor, AUTHOR, &EDITOR)
        } else {
            (self.descriptor.root_key, ActorId::ROOT, &ROOT)
        };
        let op = Op {
            rules: 1,
            repo: self.pin,
            target,
            branch: BranchId::MAIN,
            signer,
            author,
            grant,
            intent: IntentId::from_u64(self.next),
            parents,
            auth_deps,
            payload,
        };
        self.next += 1;
        sign(op, secret)
    }

    pub fn grant(&mut self) -> Signed {
        self.op(
            Target::Repository,
            None,
            Frontier::root(),
            Frontier::root(),
            Payload::Grant(Grant {
                grantee: self.editor,
                authors: vec![AuthorEntry {
                    actor: AUTHOR,
                    kind: ActorKind::Person,
                    label: "editor".into(),
                }],
                main: true,
                proposals: ProposalScope::None,
                caps: Caps(Caps::ALL_V1),
                lease_term: 0,
                enrolment: None,
                label: "grant".into(),
            }),
        )
    }

    pub fn doc(&mut self, grant: OpId, tree: Option<OpId>) -> Signed {
        self.op(
            Target::Tree,
            Some(grant),
            tree.into_iter().collect(),
            [grant].into(),
            Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("doc-{}", self.next),
            }),
        )
    }

    pub fn edit(&mut self, doc: OpId, grant: OpId, parents: Frontier, auth: Frontier) -> Signed {
        self.op(
            Target::Doc(NodeId(doc.0)),
            Some(grant),
            parents,
            auth,
            Payload::Insert {
                pos: 0,
                text: "x".into(),
            },
        )
    }

    pub fn anchor(&mut self, grant: OpId, frontier: Frontier) -> Signed {
        self.op(
            Target::Repository,
            Some(grant),
            [grant].into(),
            frontier.clone(),
            Payload::Anchor(Anchor {
                name: "anchor".into(),
                message: String::new(),
                frontier,
            }),
        )
    }

    #[cfg(feature = "measurement-fixtures")]
    pub fn same_intent(signed: Signed, prior: &Signed) -> Signed {
        let mut op = signed.op;
        op.intent = prior.op.intent;
        sign(op, &EDITOR)
    }
}

pub(super) fn ingest(store: &mut Store, frames: &[Signed]) -> Result<()> {
    for batch in frames.chunks(256) {
        let refs: Vec<_> = batch.iter().map(|s| s.frame.as_slice()).collect();
        ensure!(refs.iter().map(|b| b.len()).sum::<usize>() <= 4 << 20);
        let responses = store.deliver_batch(&refs, &|| None)?;
        ensure!(
            responses
                .iter()
                .all(|r| *r == Response::New(State::Admitted)),
            "fixture: {responses:?}"
        );
    }
    Ok(())
}

pub(super) fn digest(frames: &[Signed]) -> Result<String> {
    struct Frames<'a> {
        remaining: &'a [u8],
        next: std::slice::Iter<'a, Signed>,
    }
    impl std::io::Read for Frames<'_> {
        fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
            if self.remaining.is_empty()
                && let Some(frame) = self.next.next()
            {
                self.remaining = &frame.frame;
            }
            self.remaining.read(buf)
        }
    }
    let reader = Frames {
        remaining: &[],
        next: frames.iter(),
    };
    Ok(crate::spike2::store::hex(
        &crate::b3::sha256::digest_reader(reader)?,
    ))
}

pub(super) fn options(replica_budget: u64) -> Options<'static> {
    Options {
        replica_budget,
        delivery: DeliveryBudget {
            total_bytes: 0,
            ..DeliveryBudget::default()
        },
        ..Options::default()
    }
}
