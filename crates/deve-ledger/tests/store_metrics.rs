//! Exercise the counting backend through the public store API. This test
//! can also run as an external consumer, where dev-deps don't enable `testkit`.
#![cfg(all(unix, feature = "store-metrics"))]

use deve_ledger::store::{Options, Store};
use deve_ledger::{
    Descriptor, RULES_V1, Response, State, encode, encode_frame, op_id, public_key, repo_id,
    sign_op,
};
use deve_model::{
    ActorId, ActorKind, AuthorEntry, BranchId, Caps, Grant, IntentId, Op, Payload, ProposalScope,
    Target,
};
use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

struct Directory(PathBuf);

impl Drop for Directory {
    fn drop(&mut self) {
        fs::remove_dir_all(&self.0).unwrap();
    }
}

#[test]
fn store_metrics_count_durable_write() {
    let path = std::env::temp_dir().join(format!(
        "deve-ledger-metrics-{}-{}",
        std::process::id(),
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir(&path).unwrap();
    let directory = Directory(path);

    let seed = [1; 32];
    let descriptor = Descriptor {
        root_key: public_key(&seed),
        nonce: [0; 16],
    };
    let repo = repo_id(&descriptor.root_key, &descriptor.nonce);
    let clock = || None;
    let mut store =
        Store::create(&directory.0, &descriptor, repo, Options::default(), &clock).unwrap();
    let body = encode(&Op {
        rules: RULES_V1,
        repo,
        target: Target::Repository,
        branch: BranchId::MAIN,
        signer: descriptor.root_key,
        author: ActorId::ROOT,
        grant: None,
        intent: IntentId::from_u64(1),
        parents: Default::default(),
        auth_deps: Default::default(),
        payload: Payload::Grant(Grant {
            grantee: public_key(&[2; 32]),
            authors: vec![AuthorEntry {
                actor: ActorId([3; 32]),
                kind: ActorKind::Person,
                label: "author".into(),
            }],
            main: true,
            proposals: ProposalScope::None,
            caps: Caps(Caps::ALL_V1),
            lease_term: 0,
            enrolment: None,
            label: "device".into(),
        }),
    });
    let id = op_id(&body);
    let signature = sign_op(&seed, &body);
    let frame = encode_frame(&body, &signature);
    assert_eq!(store.state(&id).unwrap(), None);
    let before = store.storage_io();
    assert_eq!(
        store.deliver(&frame, &clock).unwrap(),
        Response::New(State::Admitted)
    );
    let after = store.storage_io();
    eprintln!("store_metrics_count_durable_write: before={before:?} after={after:?}");
    assert!(after.writes > before.writes && after.written_bytes > before.written_bytes);
    assert!(after.syncs > before.syncs);
    store.close().unwrap();

    let store = Store::open(&directory.0, repo, Options::default(), &clock).unwrap();
    assert_eq!(store.state(&id).unwrap(), Some(State::Admitted));
    assert_eq!(store.kept_signature(&id).unwrap(), Some(signature));
    store.close().unwrap();
}
