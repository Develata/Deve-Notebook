//! A replay checks each distinct signer once, and still refuses a bad one.
use super::{admit, create, setup};
use crate::harness::{insert, node, text_op};
use crate::persistent::Directory;
use crate::support::World;
use deve_ledger::store::{Options, Store, StoreError, with_hook_counts};
use deve_ledger::{encode, encode_frame, key_is_valid, op_id, public_key};
use deve_model::{NodeId, OpId, SignerKey, Target};

/// A document of `signers.len()` characters whose row `i` names
/// `signers[i]`. A replay checks keys and causality, not signatures.
fn with_log(signers: &[SignerKey], f: impl FnOnce(&Store, NodeId)) {
    let dir = Directory::new();
    let world = World::build();
    let mut store = create(&dir, Options::default());
    setup(&mut store, &world);
    let doc = node(&world, "c0");
    let mut rows = Vec::new();
    let mut parents: Vec<OpId> = vec![];
    let mut admitted: Vec<OpId> = vec![];
    for (i, &signer) in signers.iter().enumerate() {
        let auth = if i == 0 { vec![world.id("c0")] } else { vec![] };
        let real = text_op(
            &world,
            "c0",
            insert(i as u32, "x"),
            &admitted,
            &auth,
            1000 + i as u64,
        );
        admit(&mut store, &real);
        admitted = vec![real.id];
        let mut op = real.op;
        op.signer = signer;
        op.parents = parents.iter().copied().collect();
        let body = encode(&op);
        parents = vec![op_id(&body)];
        rows.push(encode_frame(&body, &real.signature));
    }
    for (seq, row) in rows.iter().enumerate() {
        store
            .test_write_log(Target::Doc(doc), seq as u64, row)
            .unwrap();
    }
    f(&store, doc);
}

fn read(store: &Store, doc: NodeId) -> (Result<usize, StoreError>, u64) {
    let (text, counts) = with_hook_counts(|| store.text(&doc));
    (
        text.map(|text| text.unwrap().chars().count()),
        counts.key_checks,
    )
}

#[test]
fn trusted_signers_are_checked_once_per_replay() {
    let [a, b] = [1, 2].map(|n| public_key(&[n; 32]));
    with_log(&[a, b, a, a, b, a], |store, doc| {
        // Each replay checks again: nothing is kept between two of them.
        for _ in 0..2 {
            let (text, checks) = read(store, doc);
            assert_eq!((text.unwrap(), checks), (6, 2));
        }
    });
}

#[test]
fn trusted_more_signers_than_the_memory() {
    let signers: Vec<_> = (0..40).map(|n| public_key(&[n; 32])).collect();
    let twice = [signers.as_slice(), &signers].concat();
    with_log(&twice, |store, doc| {
        let (text, checks) = read(store, doc);
        assert_eq!(text.unwrap(), 80);
        // More than one check per signer: the memory did not grow to hold
        // them all. Never more than one per row.
        assert!(checks > 40 && checks <= 80, "{checks}");
    });
}

/// The bad key comes right after rows with a good one that differs from it
/// in a single byte, with more rows behind it.
#[test]
fn trusted_corrupt_signer_after_its_neighbour() {
    let good = public_key(&[1; 32]);
    for i in [0, 1, 15, 30, 31] {
        let bad = (1..=u8::MAX)
            .map(|x| {
                let mut key = good;
                key.0[i] ^= x;
                key
            })
            .find(|key| !key_is_valid(key))
            .unwrap();
        with_log(&[good, good, bad, good], |store, doc| {
            let (text, checks) = read(store, doc);
            assert!(
                matches!(text, Err(StoreError::StoreCorrupt("stored op body"))),
                "byte {i}: {text:?}"
            );
            assert_eq!(checks, 2);
            assert!(matches!(read(store, doc).0, Err(StoreError::StoreStopped)));
        });
    }
}
