//! P4b public L0 seeds only. Store setup and every submission use real redb.
mod author;
mod bootstrap;
mod cuts;
mod entries;
pub(crate) mod initialization;
mod recovery;
mod rejected;
mod scale;

use super::{
    device::{DeviceKey, KeyStore},
    identity_store::{Entry, IdentityStore},
    init::{InitError, Initialized, Locations, Mode, Presented, Progress},
    root_file::{Passphrase, UnlockOptions},
    root_payload::RootPayload,
    root_signer::RootSigner,
};
use deve_ledger::{
    Descriptor, Response, State, encode, encode_frame, op_id, parse_frame, public_key, sign_op,
    store::{
        Clock, Options, Receipt, ReceiptState, RequestStatus, Settlement, Store,
        codec::RequestKey,
        identity::{Cut, Grants},
    },
};
use deve_model::*;
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
};
use tempfile::TempDir;

thread_local! {
    pub(crate) static DEVICE_SEED:Cell<Option<u8>>=const{Cell::new(None)};
    pub(crate) static ROOT_SEED:Cell<Option<u8>>=const{Cell::new(None)};
}

fn pass() -> Passphrase {
    "public-p4b-test".to_owned().into()
}
/// The user who gives the test's passphrase whenever it is asked for.
fn asked(_new: bool) -> Option<Passphrase> {
    Some(pass())
}
fn root(seed: u8) -> RootPayload {
    RootPayload::from_seed(&[seed; 32], [if seed == 1 { 0 } else { seed }; 16])
}
fn descriptor(root: &RootPayload) -> Descriptor {
    Descriptor {
        root_key: root.public_key(),
        nonce: root.nonce(),
    }
}
const NOW: Clock<'static> = &|| Some(1234);
fn who(seed: u8) -> SignerKey {
    public_key(&[seed; 32])
}
fn key(seed: u8, n: u64) -> RequestKey {
    RequestKey {
        creating_key: who(seed),
        request_id: IntentId::from_u64(n).0,
    }
}
fn rights(device: u8, actor: ActorId) -> Grant {
    Grant {
        grantee: who(device),
        authors: vec![AuthorEntry {
            actor,
            kind: ActorKind::Person,
            label: "owner".into(),
        }],
        main: true,
        proposals: ProposalScope::Any,
        caps: Caps(Caps::ALL_V1),
        lease_term: 0,
        enrolment: None,
        label: "local-device".into(),
    }
}
fn person() -> ActorId {
    ActorId::from_u64(42)
}
fn id(frame: &[u8]) -> OpId {
    op_id(parse_frame(frame).unwrap().body)
}
fn frame(op: &Op, seed: u8) -> Vec<u8> {
    let body = encode(op);
    encode_frame(&body, &sign_op(&[seed; 32], &body))
}
fn move_frame(
    repo: RepoId,
    seed: u8,
    actor: ActorId,
    grant: OpId,
    extra: &[OpId],
    n: u64,
) -> Vec<u8> {
    frame(
        &Op {
            rules: 1,
            repo,
            target: Target::Tree,
            branch: BranchId::MAIN,
            signer: who(seed),
            author: actor,
            grant: Some(grant),
            intent: IntentId::from_u64(n),
            parents: Frontier::root(),
            auth_deps: [grant].into_iter().chain(extra.iter().copied()).collect(),
            payload: Payload::Move(TreeMove {
                child: NodeRef::New(NodeKind::Doc),
                new_parent: NodeId::ROOT,
                name: format!("document-{n}"),
            }),
        },
        seed,
    )
}
fn anchor(repo: RepoId, grant: OpId, n: u64) -> Vec<u8> {
    frame(
        &Op {
            rules: 1,
            repo,
            target: Target::Repository,
            branch: BranchId::MAIN,
            signer: who(2),
            author: person(),
            grant: Some(grant),
            intent: IntentId::from_u64(n),
            parents: Frontier::from([grant]),
            auth_deps: Frontier::root(),
            payload: Payload::Anchor(Anchor {
                name: "test".into(),
                message: String::new(),
                frontier: Frontier::root(),
            }),
        },
        2,
    )
}
fn first(root: &RootPayload, device: u8, n: u64) -> Vec<u8> {
    RootSigner::new(root)
        .grant(
            IntentId::from_u64(n),
            Frontier::root(),
            Frontier::root(),
            rights(device, person()),
        )
        .unwrap()
}
fn open(path: &Path, root: &RootPayload) -> Store {
    Store::open(path, root.repo_id(), Options::default(), NOW).unwrap()
}
fn db(path: &Path, root: &RootPayload) -> Store {
    Store::create(
        path,
        &descriptor(root),
        root.repo_id(),
        Options::default(),
        NOW,
    )
    .unwrap()
}
fn committed(answer: Settlement) -> Receipt {
    let Settlement::Receipt(r) = answer else {
        panic!("expected receipt: {answer:?}")
    };
    assert_eq!(r.state, ReceiptState::Committed);
    r
}
fn submit(store: &mut Store, seed: u8, n: u64, frames: Vec<Vec<u8>>) -> Receipt {
    let entry = Entry::new(store.repo(), key(seed, n), frames).unwrap();
    committed(store.settle(&entry, NOW).unwrap())
}
fn signatures() -> usize {
    crate::test_support::SIGNATURES.get()
}

struct Paths {
    dev: PathBuf,
    config: PathBuf,
    root: PathBuf,
    store: PathBuf,
}
impl Paths {
    fn new(base: &Path) -> Self {
        Self {
            dev: base.join("dev"),
            config: base.join("config"),
            root: base.join("root.age"),
            store: base.join("store"),
        }
    }
    fn places(&self) -> Locations<'_> {
        Locations {
            device: &self.dev,
            config: &self.config,
            root: &self.root,
            store: &self.store,
        }
    }
    fn run(&self, mode: Mode<'_>) -> Result<Initialized, InitError> {
        let store = crate::identity_store::Direct {
            options: Options::default(),
            clock: NOW,
        };
        super::init::run(
            store,
            &self.places(),
            mode,
            &mut asked,
            UnlockOptions::STANDARD,
            NOW,
            &Progress::default(),
        )
    }
    fn create(&self) -> Result<Initialized, InitError> {
        self.run(Mode::Create {
            person: None,
            device: None,
            presenter: &mut |_| Ok(Presented::Shown),
        })
    }
    fn record(&self) -> Vec<u8> {
        fs::read(self.config.join("init.request")).unwrap()
    }
    fn pin(&self) -> RepoId {
        RepoId(
            fs::read(self.config.join("repo.pin"))
                .unwrap()
                .try_into()
                .unwrap(),
        )
    }
}
fn fixtures(device: u8, root: u8) {
    deve_local::test_support::observe_identity(crate::test_support::identity);
    DEVICE_SEED.set(Some(device));
    ROOT_SEED.set(Some(root));
}
fn created(out: Initialized) -> (ActorId, OpId, Receipt) {
    let Initialized::Created {
        actor,
        grant,
        receipt,
        ..
    } = out
    else {
        panic!("create")
    };
    (actor, grant, *receipt)
}
