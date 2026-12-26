use super::*;
use deve_ledger::Ledger;
use deve_ledger::store::identity::{GrantAtCut, IdentityError};
use std::collections::BTreeSet;

fn closure(ledger: &Ledger, roots: impl IntoIterator<Item = OpId>) -> BTreeSet<OpId> {
    let mut ids = BTreeSet::new();
    let mut stack: Vec<_> = roots.into_iter().collect();
    while let Some(id) = stack.pop() {
        if ids.insert(id) {
            assert_eq!(ledger.state(&id), Some(State::Admitted));
            let op = ledger.op(&id).unwrap();
            stack.extend(op.parents.iter().chain(op.auth_deps.iter()).copied());
        }
    }
    ids
}
pub(super) fn compare(store: &Store, ledger: &Ledger, cut: &Cut, device: SignerKey) {
    let members = match cut {
        Cut::Tip => ledger
            .ops()
            .filter_map(|(id, state)| (state == State::Admitted).then_some(id))
            .collect(),
        Cut::Frontier(f) => closure(ledger, f.iter().copied()),
    };
    let roots: Vec<_> = members
        .iter()
        .copied()
        .filter(|id| {
            matches!(
                ledger.op(id).unwrap().payload,
                Payload::Grant(_) | Payload::Revocation(_)
            )
        })
        .collect();
    // Independent per-candidate reference, including a path through a device op.
    let mut heads: BTreeSet<_> = roots.iter().copied().collect();
    for &id in &roots {
        let op = ledger.op(&id).unwrap();
        for ancestor in closure(
            ledger,
            op.parents.iter().chain(op.auth_deps.iter()).copied(),
        ) {
            heads.remove(&ancestor);
        }
    }
    let mut grants = Vec::new();
    for &id in &roots {
        if let Payload::Grant(grant) = &ledger.op(&id).unwrap().payload
            && grant.grantee == device
        {
            let revocations = roots.iter().copied().filter(|candidate| {
                matches!(ledger.op(candidate).unwrap().payload, Payload::Revocation(r) if r.grant == id)
            });
            grants.push(GrantAtCut {
                id,
                grant: grant.clone(),
                revocations: revocations.collect(),
            });
        }
    }
    assert_eq!(store.identity_closure(cut).unwrap(), members);
    let got = store.identity_cut(cut, Grants::Key(device)).unwrap();
    assert_eq!(got.heads, heads.into_iter().collect());
    assert_eq!(got.grants, grants);
}

#[test]
fn v1_reference_closure_heads_and_revocation_past() {
    let root = root(1);
    let signer = RootSigner::new(&root);
    let a = first(&root, 2, 1);
    let b = signer
        .grant(
            IntentId::from_u64(2),
            Frontier::root(),
            [id(&a)].into(),
            rights(5, person()),
        )
        .unwrap();
    let c = first(&root, 2, 3);
    let d = anchor(root.repo_id(), id(&a), 4);
    let e = signer
        .grant(
            IntentId::from_u64(5),
            [id(&d)].into(),
            Frontier::root(),
            rights(2, person()),
        )
        .unwrap();
    let revoke = |intent| {
        signer
            .revoke(
                IntentId::from_u64(intent),
                [id(&b)].into(),
                Frontier::root(),
                Revocation {
                    grant: id(&a),
                    reason: RevocationReason::Revoked,
                },
            )
            .unwrap()
    };
    let r1 = revoke(6);
    let r2 = revoke(7);
    let parked = signer
        .grant(
            IntentId::from_u64(8),
            [OpId::from_u64(888)].into(),
            Frontier::root(),
            rights(2, person()),
        )
        .unwrap();
    let bad = signer
        .revoke(
            IntentId::from_u64(9),
            [id(&a)].into(),
            Frontier::root(),
            Revocation {
                grant: id(&d),
                reason: RevocationReason::Revoked,
            },
        )
        .unwrap();
    let frames = [&a, &b, &c, &d, &e, &r1, &r2, &parked, &bad];
    for seed in [3u64, 71, 105, 0x715c] {
        let dir = TempDir::new().unwrap();
        let mut store = db(dir.path(), &root);
        let mut ledger = Ledger::new(root.repo_id(), &descriptor(&root), &[1]).unwrap();
        let mut order: Vec<_> = (0..frames.len()).collect();
        let mut x = seed;
        for i in (1..order.len()).rev() {
            x = x.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            order.swap(i, ((x >> 32) as usize) % (i + 1));
        }
        for i in order {
            assert_eq!(
                store.deliver(frames[i], NOW).unwrap(),
                ledger.deliver(frames[i])
            );
            compare(&store, &ledger, &Cut::Tip, who(2));
        }
        for phase in 0..3 {
            if phase == 1 {
                store.close().unwrap();
                store = open(dir.path(), &root);
            }
            if phase == 2 {
                store.rebuild_derived().unwrap();
            }
            for cut in [
                Cut::Tip,
                Cut::Frontier(Frontier::root()),
                Cut::Frontier([id(&b)].into()),
                Cut::Frontier([id(&d), id(&c)].into()),
                Cut::Frontier([id(&e), id(&r1), id(&r2)].into()),
            ] {
                compare(&store, &ledger, &cut, who(2));
                compare(&store, &ledger, &cut, who(5));
            }
            assert_eq!(
                store
                    .identity_cut(&Cut::Frontier([id(&b)].into()), Grants::None)
                    .unwrap()
                    .heads,
                Frontier::from([id(&b)])
            );
            for unknown in [id(&parked), id(&bad), OpId::from_u64(999)] {
                let cut = store.identity_cut(&Cut::Frontier([unknown].into()), Grants::None);
                assert!(matches!(cut, Err(IdentityError::UnknownBase(id)) if id == unknown));
            }
        }
        for (n, cut) in [Cut::Tip, Cut::Frontier([id(&b), id(&c)].into())]
            .into_iter()
            .enumerate()
        {
            let entry = crate::entries::revoke_grant(
                &store,
                &signer,
                key(2, 20 + n as u64),
                &cut,
                IntentId::from_u64(20 + n as u64),
                Revocation {
                    grant: id(&a),
                    reason: RevocationReason::Revoked,
                },
            )
            .unwrap();
            let op = deve_ledger::decode_frame(&entry.frames()[0]).unwrap().0.op;
            let covered = closure(&ledger, op.parents.iter().copied());
            let all = match cut {
                Cut::Tip => ledger
                    .ops()
                    .filter_map(|(id, s)| (s == State::Admitted).then_some(id))
                    .collect(),
                Cut::Frontier(f) => closure(&ledger, f.iter().copied()),
            };
            for g in all
                .iter()
                .filter(|id| matches!(ledger.op(id).unwrap().payload, Payload::Grant(_)))
            {
                assert!(covered.contains(g));
            }
            assert!(op.auth_deps.is_empty());
        }
    }
}

#[test]
fn uninitialized_with_parked_or_refused_entries_and_author_is_unique() {
    let root = root(1);
    let signer = RootSigner::new(&root);
    let parked = signer
        .grant(
            IntentId::from_u64(1),
            [OpId::from_u64(987)].into(),
            Frontier::root(),
            rights(2, person()),
        )
        .unwrap();
    for kind in 0..4 {
        let dir = TempDir::new().unwrap();
        let mut s = db(dir.path(), &root);
        assert!(s.identity_empty().unwrap());
        let frames = match kind {
            2 => vec![vec![]],
            3 => vec![first(&root, 2, 1), parked.clone()],
            _ => vec![parked.clone()],
        };
        let e = Entry::new(s.repo(), key(2, 1), frames).unwrap();
        if kind == 0 {
            assert_eq!(
                s.deliver(&parked, NOW).unwrap(),
                Response::New(State::Parked)
            );
        } else {
            assert_eq!(s.settle(&e, NOW).unwrap(), Settlement::NotInitialized);
        }
        s.close().unwrap();
        let s = open(dir.path(), &root);
        assert!(s.empty().unwrap());
        assert_eq!(s.identity_empty().unwrap(), kind != 0);
        assert_eq!(
            s.status(e.key(), e.digest()).unwrap(),
            RequestStatus::Unknown
        );
        assert_eq!(s.ops().unwrap().len(), usize::from(kind == 0));
    }
    let dir = TempDir::new().unwrap();
    let mut s = db(dir.path(), &root);
    assert!(!s.identity_author(who(2)).unwrap().has_grant);
    let g = first(&root, 2, 1);
    submit(&mut s, 2, 1, vec![g]);
    for (n, actor, expected) in [
        (2, person(), Some(person())),
        (3, ActorId::from_u64(7), None),
    ] {
        let grant = crate::entries::grant(
            &s,
            &signer,
            key(2, n),
            &Cut::Tip,
            IntentId::from_u64(n),
            rights(2, actor),
        )
        .unwrap();
        committed(s.settle(&grant, NOW).unwrap());
        let author = s.identity_author(who(2)).unwrap();
        assert!(author.has_grant);
        assert_eq!(author.author, expected);
    }
    let mut several = rights(5, person());
    several.authors.push(AuthorEntry {
        actor: ActorId::from_u64(43),
        kind: ActorKind::ExternalEditor,
        label: "editor".into(),
    });
    let entry = crate::entries::grant(
        &s,
        &signer,
        key(2, 4),
        &Cut::Tip,
        IntentId::from_u64(4),
        several,
    )
    .unwrap();
    committed(s.settle(&entry, NOW).unwrap());
    let author = s.identity_author(who(5)).unwrap();
    assert!(author.has_grant);
    assert_eq!(author.author, Some(person()));
}
