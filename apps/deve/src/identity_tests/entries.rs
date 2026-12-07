use super::initialization::Recording;
use super::*;
use crate::entries::{
    self, DeviceRevocation, EntryError,
    batch::{self, Invocation, Preparation, Prepared},
};
use crate::identity_store::SubmitError;
use crate::root_signer::RootSignError;

fn action() -> DeviceRevocation {
    DeviceRevocation {
        cut: Cut::Tip,
        intent: IntentId::from_u64(55),
        device: who(2),
        reason: RevocationReason::Revoked,
    }
}
fn add(s: &mut Store, signer: &RootSigner<'_>, n: u64, device: u8) -> OpId {
    let entry = entries::grant(
        s,
        signer,
        key(2, n),
        &Cut::Tip,
        IntentId::from_u64(n),
        rights(device, person()),
    )
    .unwrap();
    committed(s.settle(&entry, NOW).unwrap()).inline_ops[0].id
}
fn ready(out: batch::Progress) -> Prepared {
    let Preparation::Ready(p) = out.next else {
        panic!("expected ready: {out:?}")
    };
    p
}

#[test]
fn round_trip_before_signature_and_ordinary_genesis_settlement() {
    let root = root(1);
    let signer = RootSigner::new(&root);
    let mut bad = rights(2, person());
    bad.caps = Caps(0x0021);
    let before = signatures();
    assert!(matches!(
        signer.grant(
            IntentId::from_u64(1),
            Frontier::root(),
            Frontier::root(),
            bad
        ),
        Err(RootSignError::Invalid(_))
    ));
    assert_eq!(before, signatures());
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    let a = first(&root, 2, 1);
    let b = first(&root, 5, 2);
    let both = Entry::new(s.repo(), key(2, 1), vec![a.clone(), b]).unwrap();
    let receipt = committed(s.settle(&both, NOW).unwrap());
    assert_eq!(receipt.op_count, 2);
    assert_eq!(committed(s.settle(&both, NOW).unwrap()), receipt);
    let conflict = Entry::new(s.repo(), key(2, 1), vec![a.clone()]).unwrap();
    assert_eq!(
        s.settle(&conflict, NOW).unwrap(),
        Settlement::RequestConflict
    );
    let other = Entry::new(s.repo(), key(5, 1), vec![a]).unwrap();
    assert!(matches!(
        s.settle(&other, NOW),
        Err(SubmitError::InitLedgerNotEmpty)
    ));
    assert_eq!(
        s.status(other.key(), other.digest()).unwrap(),
        RequestStatus::Unknown
    );
    assert_eq!(s.ops().unwrap().len(), 2);
}

#[test]
fn atomic_size_no_send_and_revoke_by_grant() {
    let root = root(1);
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    let signer = RootSigner::new(&root);
    submit(&mut s, 2, 1, vec![first(&root, 2, 1)]);
    let g = add(&mut s, &signer, 2, 2);
    let count = signatures();
    assert!(matches!(
        entries::atomic(&s, &signer, key(2, 4), &action(), 317),
        Err(EntryError::RevocationTooLarge {
            bytes: 595,
            grants: 2,
            ..
        })
    ));
    assert_eq!(signatures(), count);
    assert_eq!(s.ops().unwrap().len(), 2);
    let bad = Revocation {
        grant: OpId::from_u64(987),
        reason: RevocationReason::Revoked,
    };
    let count = signatures();
    assert!(matches!(
        entries::revoke_grant(
            &s,
            &signer,
            key(2, 4),
            &Cut::Tip,
            IntentId::from_u64(4),
            bad
        ),
        Err(EntryError::NotAGrantAtCut)
    ));
    assert_eq!(count, signatures());
    let by_grant = entries::revoke_grant(
        &s,
        &signer,
        key(2, 4),
        &Cut::Tip,
        IntentId::from_u64(4),
        Revocation { grant: g, ..bad },
    )
    .unwrap();
    committed(s.settle(&by_grant, NOW).unwrap());
    let rest = entries::revoke_device(&s, &signer, key(2, 5), &action()).unwrap();
    committed(s.settle(rest.entry.as_ref().unwrap(), NOW).unwrap());
    assert!(!s.identity_author(who(2)).unwrap().has_grant);
    assert!(
        entries::revoke_device(&s, &signer, key(2, 6), &action())
            .unwrap()
            .entry
            .is_none()
    );
    let later = add(&mut s, &signer, 10, 2);
    assert_eq!(rest.final_check(&s).unwrap(), [later]);
}

#[test]
fn batch_kill_resume_chains_on_own_tail_and_warns() {
    let root = root(1);
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    let signer = RootSigner::new(&root);
    submit(&mut s, 2, 1, vec![first(&root, 2, 1)]);
    add(&mut s, &signer, 2, 2);
    add(&mut s, &signer, 3, 2);
    let inv = Invocation {
        instance: dir.path(),
        creating_key: who(2),
        device: who(2),
        reason: RevocationReason::Revoked,
    };
    let mut record = batch::begin(&s, dir.path(), who(2), action()).unwrap();
    let ids = record.grants.clone();
    let bound = 317;
    let initial = ready(batch::prepare_with_limit(&s, &signer, &inv, &mut record, bound).unwrap());
    let recorded = record.clone();
    let count = signatures();
    s.close().unwrap();
    let mut s = Recording::new(open(dir.path(), &root));
    let mut record = recorded;
    let resumed = ready(batch::prepare_with_limit(&s, &signer, &inv, &mut record, bound).unwrap());
    assert_eq!(signatures(), count);
    assert_eq!(record.batches.len(), 1);
    assert_eq!(resumed.entry(), initial.entry());
    assert_eq!(
        record.batches[0].frames.as_ref().unwrap(),
        resumed.entry().frames()
    );
    super::initialization::BATCH_HANDOFF.set(Some(initial.entry().clone()));
    assert!(matches!(
        batch::send(&mut s, Path::new("another-instance"), &resumed, NOW),
        Err(SubmitError::JournalCorrupt)
    ));
    let own_tail =
        committed(batch::send(&mut s, dir.path(), &resumed, NOW).unwrap()).inline_ops[0].id;
    assert_eq!(own_tail, record.batches[0].end);
    assert_eq!(
        s.cut(&Cut::Tip, Grants::Key(who(2)))
            .unwrap()
            .grants
            .iter()
            .filter(|g| g.revocations.is_empty())
            .count(),
        2
    );
    submit(
        &mut s.store,
        2,
        20,
        vec![move_frame(
            root.repo_id(),
            2,
            person(),
            ids[2],
            &[own_tail],
            20,
        )],
    );
    let external = entries::revoke_grant(
        &s,
        &signer,
        key(2, 21),
        &Cut::Tip,
        IntentId::from_u64(21),
        Revocation {
            grant: ids[1],
            reason: inv.reason,
        },
    )
    .unwrap();
    committed(s.store.settle(&external, NOW).unwrap());
    let later = add(&mut s.store, &signer, 22, 2);
    record.batches[0].frames = None;
    let count = signatures();
    let progress = batch::prepare_with_limit(&s, &signer, &inv, &mut record, bound).unwrap();
    assert_eq!(progress.done, [0]);
    let next = ready(progress);
    assert_eq!(signatures(), count + 1);
    assert_eq!(record.batches[1].grants, [ids[2]]);
    assert_eq!(record.batches[1].start, Some(own_tail));
    assert_eq!(
        deve_ledger::decode_frame(&next.entry().frames()[0])
            .unwrap()
            .0
            .op
            .parents,
        Frontier::from([own_tail])
    );
    let b = &record.batches[1];
    let published = Entry::new(
        record.repo,
        RequestKey {
            creating_key: record.creating_key,
            request_id: b.request_id,
        },
        b.frames.clone().unwrap(),
    )
    .unwrap();
    assert_eq!(published.digest(), b.digest);
    super::initialization::BATCH_HANDOFF.set(Some(published));
    committed(batch::send(&mut s, dir.path(), &next, NOW).unwrap());
    assert!(super::initialization::BATCH_HANDOFF.take().is_none());
    let count = signatures();
    let end = batch::prepare_with_limit(&s, &signer, &inv, &mut record, bound).unwrap();
    assert_eq!(end.done, [0, 1]);
    assert!(end.pending.is_empty());
    assert!(end.unsent.is_empty());
    assert!(matches!(end.next,Preparation::Complete(ref g) if g==&[later]));
    assert_eq!(signatures(), count);
}

#[test]
fn batch_rejects_another_repo_instance_or_creating_key() {
    let root = root(1);
    let dir = TempDir::new().unwrap();
    let mut store = db(dir.path(), &root);
    submit(&mut store, 2, 1, vec![first(&root, 2, 1)]);
    let store = Recording::new(store);
    let signer = RootSigner::new(&root);
    let inv = Invocation {
        instance: dir.path(),
        creating_key: who(2),
        device: who(2),
        reason: RevocationReason::Revoked,
    };
    let record = batch::begin(&store, inv.instance, inv.creating_key, action()).unwrap();
    let mismatches = [
        batch::ActionRecord {
            repo: RepoId([5; 32]),
            ..record.clone()
        },
        batch::ActionRecord {
            instance: dir.path().join("other"),
            ..record.clone()
        },
        batch::ActionRecord {
            creating_key: who(5),
            ..record
        },
    ];
    let before = signatures();
    for mut mismatch in mismatches {
        assert!(matches!(
            batch::prepare(&store, &signer, &inv, &mut mismatch),
            Err(EntryError::JournalCorrupt)
        ));
        assert!(mismatch.batches.is_empty());
    }
    assert_eq!(store.sends, 0);
    assert_eq!(signatures(), before);
}

#[test]
fn batch_rejects_start_outside_the_recorded_tail() {
    let root = root(1);
    let dir = TempDir::new().unwrap();
    let mut store = db(dir.path(), &root);
    submit(&mut store, 2, 1, vec![first(&root, 2, 1)]);
    let signer = RootSigner::new(&root);
    add(&mut store, &signer, 2, 2);
    let inv = Invocation {
        instance: dir.path(),
        creating_key: who(2),
        device: who(2),
        reason: RevocationReason::Revoked,
    };
    let mut record = batch::begin(&store, inv.instance, inv.creating_key, action()).unwrap();
    let first = ready(batch::prepare_with_limit(&store, &signer, &inv, &mut record, 317).unwrap());
    committed(batch::send(&mut store, inv.instance, &first, NOW).unwrap());
    let second = ready(batch::prepare_with_limit(&store, &signer, &inv, &mut record, 317).unwrap());
    assert_eq!(record.batches[1].start, Some(record.batches[0].end));
    record.batches[1].start = None;

    let store = Recording::new(store);
    let before = signatures();
    assert!(matches!(
        batch::prepare(&store, &signer, &inv, &mut record),
        Err(EntryError::JournalCorrupt)
    ));
    assert_eq!(store.sends, 0);
    assert_eq!(signatures(), before);
    assert_eq!(
        store
            .status(second.entry().key(), second.entry().digest())
            .unwrap(),
        RequestStatus::Unknown
    );
}

#[test]
fn frameless_batch_uses_original_grants_and_matching_receipt() {
    let root = root(1);
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    let signer = RootSigner::new(&root);
    submit(&mut s, 2, 1, vec![first(&root, 2, 1)]);
    add(&mut s, &signer, 2, 2);
    let inv = Invocation {
        instance: dir.path(),
        creating_key: who(2),
        device: who(2),
        reason: RevocationReason::Revoked,
    };
    let mut r = batch::begin(&s, dir.path(), who(2), action()).unwrap();
    let p = ready(batch::prepare_with_limit(&s, &signer, &inv, &mut r, 317).unwrap());
    let grant = r.batches[0].grants[0];
    r.batches[0].frames = None;
    let external = entries::revoke_grant(
        &s,
        &signer,
        key(2, 20),
        &Cut::Tip,
        IntentId::from_u64(20),
        Revocation {
            grant,
            reason: inv.reason,
        },
    )
    .unwrap();
    committed(s.settle(&external, NOW).unwrap());
    let mut corrupt = r.clone();
    corrupt.batches[0].digest[0] ^= 1;
    assert!(matches!(
        batch::prepare(&s, &signer, &inv, &mut corrupt),
        Err(EntryError::JournalCorrupt)
    ));
    let before = signatures();
    let resumed = ready(batch::prepare_with_limit(&s, &signer, &inv, &mut r, 317).unwrap());
    assert_eq!(signatures(), before + 1);
    assert_eq!(resumed.entry(), p.entry());
    committed(batch::send(&mut s, dir.path(), &resumed, NOW).unwrap());
    let mut mismatch = r.clone();
    mismatch.batches[0].digest[0] ^= 1;
    assert!(matches!(
        batch::prepare(&s, &signer, &inv, &mut mismatch),
        Err(EntryError::JournalCorrupt)
    ));
    let mut mismatch = r.clone();
    mismatch.batches[0].request_id[0] ^= 1;
    assert!(
        batch::prepare(&s, &signer, &inv, &mut mismatch)
            .unwrap()
            .done
            .is_empty()
    );
    // A genuine rejected record under the recorded namespace/digest must
    // stop before the frameless branch. P2e intentionally takes an opaque digest.
    let mut rejected = r.clone();
    rejected.batches[0].request_id = [99; 16];
    rejected.batches[0].frames = None;
    let bad_key = RequestKey {
        creating_key: who(2),
        request_id: [99; 16],
    };
    s.settle_signed_entry(
        bad_key,
        s.repo(),
        rejected.batches[0].digest,
        &[b"malformed"],
        NOW,
    )
    .unwrap();
    let before = signatures();
    assert!(matches!(
        batch::prepare(&s, &signer, &inv, &mut rejected)
            .unwrap()
            .next,
        Preparation::Rejected(_)
    ));
    assert_eq!(before, signatures());
    assert_eq!(rejected.batches.len(), 1);
}
