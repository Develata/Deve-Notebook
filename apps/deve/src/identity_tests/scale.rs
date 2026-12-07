use super::*;
use crate::entries::{self, DeviceRevocation, EntryError, GovernanceAction, REQUEST_LIMIT};
use deve_ledger::store::codec::Detail;
use std::time::Instant;

const WIDTH: usize = 32_763;

fn flood(store: &mut Store, mut make: impl FnMut(usize) -> Vec<u8>) {
    for start in (0..WIDTH).step_by(256) {
        let frames: Vec<_> = (start..WIDTH.min(start + 256)).map(&mut make).collect();
        let refs: Vec<_> = frames.iter().map(Vec::as_slice).collect();
        assert!(
            store
                .deliver_batch(&refs, NOW)
                .unwrap()
                .iter()
                .all(|r| *r == Response::New(State::Admitted))
        );
    }
}
#[test]
fn g9_wide_root_cut() {
    const PROBE: &str = "DEVE_P4B_TEST_G9_READ";
    if let Some(path) = std::env::var_os(PROBE) {
        let store = open(Path::new(&path), &root(1));
        let start = Instant::now();
        let stats = store.identity_cut(&Cut::Tip, Grants::None).unwrap();
        assert_eq!(stats.heads.len(), WIDTH);
        eprintln!(
            "isolated G9 heads={} index_rows={} frame_reads={} wall_ms={:.3}",
            stats.heads.len(),
            stats.head_index_rows,
            stats.head_frame_reads,
            start.elapsed().as_secs_f64() * 1000.0
        );
        return;
    }
    let tmp = TempDir::new().unwrap();
    let root = root(1);
    let signer = RootSigner::new(&root);
    let mut store = db(tmp.path(), &root);
    // Production admission verifies every public test signature. Construct
    // the fixture independently of the signer being exercised below.
    let op = deve_ledger::decode_frame(&first(&root, 2, 0)).unwrap().0.op;
    flood(&mut store, |n| {
        let mut op = op.clone();
        op.intent = IntentId::from_u64(n as u64);
        frame(&op, 1)
    });
    let start = Instant::now();
    let facts = store.identity_cut(&Cut::Tip, Grants::None).unwrap();
    eprintln!(
        "G9 heads={} index_rows={} frame_reads={} wall_ms={:.3}",
        facts.heads.len(),
        facts.head_index_rows,
        facts.head_frame_reads,
        start.elapsed().as_secs_f64() * 1000.0
    );
    assert_eq!(
        (
            facts.heads.len(),
            facts.head_frame_reads,
            facts.head_index_rows
        ),
        (WIDTH, WIDTH as u64, WIDTH as u64)
    );
    let action = DeviceRevocation {
        cut: Cut::Tip,
        intent: IntentId::from_u64(50_000),
        device: who(2),
        reason: RevocationReason::Revoked,
    };
    let before = signatures();
    let Err(EntryError::BaseNotRepresentable(draft)) =
        entries::revoke_device(&store, &signer, key(2, 1), &action)
    else {
        panic!("G9")
    };
    assert_eq!(
        draft.action,
        GovernanceAction::RevokeDevice(action.device, action.reason)
    );
    assert_eq!(draft.heads, facts.heads);
    assert_eq!(draft.intent, action.intent);
    assert_eq!(
        draft.detail,
        Detail::BaseNotRepresentable {
            dag: Target::Repository,
            exact_parent_count: WIDTH as u64,
            required_bytes: 1_048_590,
            limit: 1_048_576
        }
    );
    let Err(EntryError::BaseNotRepresentable(grant)) = entries::grant(
        &store,
        &signer,
        key(2, 1),
        &Cut::Tip,
        action.intent,
        rights(5, person()),
    ) else {
        panic!("grant over G9")
    };
    assert_eq!(grant.action, GovernanceAction::Grant(rights(5, person())));
    assert_eq!(before, signatures());
    assert_eq!(
        store.request_status(key(2, 1), [0; 32]).unwrap(),
        RequestStatus::Unknown
    );
    if std::env::var_os("DEVE_P4B_MEASURE_CUT").is_some() {
        store.close().unwrap();
        let status = std::process::Command::new("/usr/bin/time")
            .arg(if cfg!(target_os = "macos") {
                "-l"
            } else {
                "-v"
            })
            .arg(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "identity_tests::scale::g9_wide_root_cut",
                "--nocapture",
            ])
            .env(PROBE, tmp.path())
            .status()
            .unwrap();
        assert!(status.success());
    }
}

#[test]
fn v2_device_flood_default_and_earlier_cut() {
    let tmp = TempDir::new().unwrap();
    let root = root(1);
    let signer = RootSigner::new(&root);
    let mut store = db(tmp.path(), &root);
    let first = first(&root, 2, 0);
    let mut ledger = deve_ledger::Ledger::new(root.repo_id(), &descriptor(&root), &[1]).unwrap();
    assert_eq!(ledger.deliver(&first), Response::New(State::Admitted));
    let g = submit(&mut store, 2, 0, vec![first]).inline_ops[0].id;
    flood(&mut store, |n| {
        let frame = anchor(root.repo_id(), g, n as u64 + 1);
        assert_eq!(ledger.deliver(&frame), Response::New(State::Admitted));
        frame
    });
    super::cuts::compare(&store, &ledger, &Cut::Tip, who(2));
    super::cuts::compare(&store, &ledger, &Cut::Frontier([g].into()), who(2));
    let facts = store.identity_cut(&Cut::Tip, Grants::None).unwrap();
    assert_eq!(facts.heads, Frontier::from([g]));
    assert_eq!(facts.head_frame_reads, 1);
    for (n, cut) in [Cut::Tip, Cut::Frontier([g].into())]
        .into_iter()
        .enumerate()
    {
        let action = DeviceRevocation {
            cut,
            intent: IntentId::from_u64(40_000 + n as u64),
            device: who(2),
            reason: RevocationReason::Revoked,
        };
        let entry = entries::revoke_device(&store, &signer, key(2, n as u64 + 1), &action)
            .unwrap()
            .entry
            .unwrap();
        assert_eq!(
            deve_ledger::decode_frame(&entry.frames()[0])
                .unwrap()
                .0
                .op
                .parents,
            Frontier::from([g])
        );
        committed(store.settle(&entry, NOW).unwrap());
    }
}

#[test]
fn canonical_request_real_atomic_boundary() {
    let root = root(1);
    let g = OpId::from_u64(1);
    let f = RootSigner::new(&root)
        .revoke(
            IntentId::from_u64(0),
            [g].into(),
            Frontier::root(),
            Revocation {
                grant: g,
                reason: RevocationReason::Revoked,
            },
        )
        .unwrap();
    assert_eq!(f.len() + 4, 278);
    for n in [60_349, 60_350] {
        let entry = Entry::new(root.repo_id(), key(2, 0), vec![f.clone(); n]).unwrap();
        let result = entries::check_size(&entry, REQUEST_LIMIT);
        if n == 60_349 {
            result.unwrap();
        } else {
            assert!(
                matches!(result,Err(EntryError::RevocationTooLarge{bytes,limit:REQUEST_LIMIT,grants:60_350}) if bytes==39+278*60_350)
            );
        }
    }
}
