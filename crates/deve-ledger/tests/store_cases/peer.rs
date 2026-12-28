use super::*;
use crate::harness::{Rng, forged};
use crate::persistent::Directory;
use deve_ledger::store::{
    DeliverySliceLimits, Limits, Options, PeerFrame, PeerSlice, Pending, Store,
};

#[test]
fn waiting_revocations_reopen() {
    let w = World::build();
    let (dir, mut s) = open(100);
    let grant = w.id("g1");
    let rv = w.get("rv1");
    let mut other = rv.op.clone();
    other.signer = crate::support::key("D1");
    let nonroot = signed(other, "D1");
    let f = frame(rv);
    let notify = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = || notify.load(std::sync::atomic::Ordering::SeqCst);
    let listen = |store: &mut Store| {
        let n = notify.clone();
        store.watch_rights(move || {
            n.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        });
    };
    listen(&mut s);
    let cap = Pending::PEER_LIMITS;
    assert_eq!(peer(&mut s, &[&f], Pending::default()).slots, [None]);
    assert_eq!(
        peer(&mut s, &[&frame(&nonroot)], cap).slots,
        [Some(Response::New(State::Parked))]
    );
    assert_eq!(count(), 0);
    assert!(peer(&mut s, &[&f], cap).commit.is_none());
    assert_eq!(count(), 1);
    assert_eq!(s.waiting_revocations(grant).unwrap(), Some(vec![rv.id]));
    s.close().unwrap();
    let mut s = Store::open(&dir.0, repo("R1"), Options::default(), &|| None).unwrap();
    listen(&mut s);
    assert_eq!(s.waiting_revocations(grant).unwrap(), Some(vec![rv.id]));
    peer(&mut s, &[&f], cap);
    assert_eq!(count(), 1);
    peer(&mut s, &[&frame(w.get("g1"))], Pending::default());
    assert_eq!(count(), 2);
    assert_eq!(s.waiting_revocations(grant).unwrap(), Some(vec![]));
    assert_eq!(s.revocations_of(&grant).unwrap(), [rv.id]);
    // A root-signed revocation whose alleged grant is a tree move.
    let mut bad = rv.op.clone();
    bad.parents = [w.id("c0")].into();
    let Payload::Revocation(r) = &mut bad.payload else {
        unreachable!()
    };
    r.grant = w.id("c0");
    let bad = signed(bad, "R");
    peer(&mut s, &[&frame(&bad)], cap);
    assert_eq!(
        s.waiting_revocations(w.id("c0")).unwrap(),
        Some(vec![bad.id])
    );
    assert_eq!(count(), 3);
    peer(&mut s, &[&frame(w.get("c0"))], cap);
    assert!(matches!(
        s.state(&bad.id).unwrap(),
        Some(State::Rejected(_))
    ));
    assert_eq!(s.waiting_revocations(w.id("c0")).unwrap(), Some(vec![]));
    assert_eq!(count(), 4);
    s.rebuild_derived().unwrap();
    assert_eq!(s.waiting_revocations(w.id("c0")).unwrap(), Some(vec![]));
}

#[test]
fn waiting_index_overflow_recovers() {
    use deve_ledger::store::{ReceiptState, Settlement, codec::RequestKey};
    let w = World::build();
    let mut frames = vec![frame(w.get("rv1"))];
    let mut waiting = Vec::new();
    for i in 0..1024 {
        let mut op = w.get("r1").op.clone();
        op.intent = IntentId::from_u64(50500 + i);
        let revocation = signed(op, "R");
        waiting.push(revocation.id);
        frames.push(frame(&revocation));
    }
    let cap = Pending {
        rows: 1025,
        ..Pending::PEER_LIMITS
    };
    let grant = frame(w.get("g1"));
    for settlement in [false, true] {
        let (_dir, mut s) = open(100);
        for chunk in frames[..1024].chunks(256) {
            let slice: Vec<_> = chunk.iter().map(Vec::as_slice).collect();
            if settlement {
                s.deliver_batch(&slice, &|| None).unwrap();
            } else {
                peer(&mut s, &slice, cap);
            }
        }
        let mut expected = waiting[..1023].to_vec();
        expected.sort_unstable();
        assert_eq!(s.waiting_revocations(w.id("g2")).unwrap(), Some(expected));
        peer(&mut s, &[&frames[1024]], cap);
        assert_eq!(s.waiting_revocations(w.id("g2")).unwrap(), None);
        // A settlement can only commit admissions, so it can cross down
        // by waking rv1, never cross up by leaving a new waiter.
        if settlement {
            let key = RequestKey {
                creating_key: crate::support::key("D1"),
                request_id: [42; 16],
            };
            let result = s
                .settle_signed_entry(key, repo("R1"), [1; 32], &[&grant], &|| None)
                .unwrap();
            assert!(matches!(result, Settlement::Receipt(r) if r.state == ReceiptState::Committed));
        } else {
            peer(&mut s, &[&grant], cap);
        }
        assert_eq!(s.state(&w.id("rv1")).unwrap(), Some(State::Admitted));
        let mut expected = waiting.clone();
        expected.sort_unstable();
        assert_eq!(s.waiting_revocations(w.id("g2")).unwrap(), Some(expected));
    }
}

fn open(limit: u64) -> (Directory, Store) {
    let dir = Directory::new();
    let store = Store::create(
        &dir.0,
        &descriptor(),
        repo("R1"),
        Options {
            limits: Limits::uniform(limit),
            ..Default::default()
        },
        &|| Some(42),
    )
    .unwrap();
    (dir, store)
}

fn peer(store: &mut Store, frames: &[&[u8]], cap: Pending) -> PeerSlice {
    let input = frames
        .iter()
        .map(|wire| PeerFrame {
            wire,
            received: None,
        })
        .collect::<Vec<_>>();
    let report = store
        .deliver_peer_slice(
            &input,
            cap,
            DeliverySliceLimits {
                time: std::time::Duration::MAX,
                ..Default::default()
            },
            &|| Some(42),
        )
        .unwrap();
    assert_eq!(report.consumed, frames.len());
    report
}

#[test]
fn random_peer_slices() {
    let d = deve_ledger::Descriptor {
        root_key: public_key(&history::ROOT_SEED),
        nonce: history::NONCE,
    };
    let mut warm = false;
    for seed in 0..16 {
        let mut rng = Rng::new(seed + 42);
        let h = history::history(seed, 24);
        let mut pair = crate::persistent::Pair::<7000>::new(history::pinned(), &d, &[1]).unwrap();
        pair.set_capacity_limit(3 + rng.below(16));
        let frames = h
            .order(seed)
            .copies
            .into_iter()
            .map(|c| h.universe.frame(c))
            .collect::<Vec<_>>();
        let mut pos = 0;
        for _ in 0..frames.len() {
            if pos == frames.len() {
                break;
            }
            let limit = 1 + rng.below(10);
            let cap = Pending {
                rows: rng.below(15) as u64,
                bytes: rng.below(5000) as u64,
            };
            let chunk = frames[pos..]
                .iter()
                .take(10)
                .map(|wire| PeerFrame {
                    wire,
                    received: match rng.below(3) {
                        0 => None,
                        1 => Some(0),
                        _ => Some(rng.next()),
                    },
                })
                .collect::<Vec<_>>();
            let reopen = rng.below(4) == 0 || pos + limit >= frames.len();
            pos += pair.peer(&chunk, cap, limit, reopen);
            warm |= !pair.store().test_hot().is_empty();
        }
        assert_eq!(pos, frames.len());
    }
    assert!(warm);
}

#[test]
fn withheld_uses_only_free_space_at_the_cold_end() {
    let w = World::build();
    let bad = frame(&text_op(&w, "m1", insert(9, "a"), &[], &[w.id("m1")], 9100));
    let mut budget = u64::MAX;
    for fits in [true, false] {
        let dir = Directory::new();
        let mut s = Store::create(
            &dir.0,
            &descriptor(),
            repo("R1"),
            Options {
                replica_budget: budget,
                ..Default::default()
            },
            &|| None,
        )
        .unwrap();
        for name in ["g1", "c0", "m1", "t0"] {
            s.deliver(&frame(w.get(name)), &|| None).unwrap();
        }
        let before = s.test_hot();
        assert_eq!(before.len(), 1);
        budget = before[0].1;
        for _ in 0..2 {
            assert_eq!(peer(&mut s, &[&bad], Pending::default()).slots, [None]);
            let after = s.test_hot();
            assert_eq!(after.len(), 1 + usize::from(fits));
            assert_eq!(after[0], before[0]);
            s.test_check_hot().unwrap();
        }
        if fits {
            let cold = s.test_hot()[1].0;
            assert_eq!(cold, node(&w, "m1"));
            let kept = peer(&mut s, &[&bad], Pending::PEER_LIMITS);
            assert!(matches!(
                kept.slots[0],
                Some(Response::New(State::Rejected(_)))
            ));
            assert_eq!(s.test_hot()[0].0, cold);
            s.test_check_hot().unwrap();
        }
    }
}

#[test]
fn withheld_is_absent() {
    let w = World::build();
    let (_dir, mut s) = open(3);
    let cap = Pending::default();
    let [c, t, r, g] = ["c0", "t0", "rv1", "g1"].map(|n| frame(w.get(n)));
    let unchanged = |s: &mut Store, input: &[&[u8]]| {
        let snapshot = s.snapshot().unwrap();
        let tables = |s: &Store| {
            [
                "pending_frames",
                "waiting",
                "ops",
                "docs",
                "dag_log",
                "heads",
                "counters",
                "delivery",
                "revocations_by_grant",
            ]
            .map(|n| s.table_rows(n).unwrap())
        };
        let before = tables(s);
        let syncs = s.storage_io().syncs;
        let result = peer(s, input, cap);
        assert_eq!(result.slots, vec![None; input.len()]);
        assert!(result.commit.is_none());
        assert_eq!(s.storage_io().syncs, syncs);
        assert_eq!(s.snapshot().unwrap(), snapshot);
        assert_eq!(tables(s), before);
        s.test_check_hot().unwrap();
    };
    unchanged(&mut s, &[&c, &t, &r, &c]);
    let bad = frame_with(w.get("c0"), &forged(w.get("c0")));
    let alt = second(&w, "c0");
    let report = peer(
        &mut s,
        &[&c, &bad, &g, &frame_with(w.get("c0"), &alt), &bad],
        cap,
    );
    assert!(matches!(
        report.slots.as_slice(),
        [
            None,
            Some(Response::CopyRefused(_)),
            Some(Response::New(State::Admitted)),
            Some(Response::New(State::Admitted)),
            Some(Response::CopyRefused(_))
        ]
    ));
    assert_eq!(s.kept_signature(&w.id("c0")).unwrap(), Some(alt));
    let mut missing = w.get("m9").op.clone();
    missing.parents = [w.id("c0")].into();
    let refused = frame(&signed(missing, "D1"));
    unchanged(&mut s, &[&refused, &refused]);
    assert_eq!(
        peer(&mut s, &[&frame(w.get("m1"))], cap).slots,
        [Some(Response::New(State::Admitted))]
    );
    let big = text_op(&w, "c0", insert(0, "abc"), &[], &[w.id("c0")], 2221);
    let invalid = text_op(&w, "c0", insert(99, "a"), &[], &[w.id("c0")], 2222);
    unchanged(&mut s, &[&frame(&invalid), &frame(&big)]);
    assert_eq!(
        peer(&mut s, &[&t], cap).slots,
        [Some(Response::New(State::Admitted))]
    );
    assert!(matches!(
        s.deliver(&frame(&big), &|| None).unwrap(),
        Response::New(State::Held(_))
    ));
    unchanged(&mut s, &[&frame(w.get("tX"))]);
    assert!(s.is_held(&node(&w, "c0")).unwrap());
    let child = text_op(&w, "m1", insert(0, "y"), &[], &[w.id("m1"), big.id], 2240);
    assert_eq!(
        peer(&mut s, &[&frame(&child)], Pending::PEER_LIMITS).slots,
        [Some(Response::New(State::Held(Hold::DependsOnHeld)))]
    );
    assert!(!s.is_held(&node(&w, "m1")).unwrap());
    assert_eq!(
        peer(&mut s, &[&frame(w.get("tm"))], cap).slots,
        [Some(Response::New(State::Admitted))]
    );
}

#[test]
fn repairs_release_room_in_order() {
    let w = World::build();
    let (_dir, mut s) = open(100);
    let [g, c, t, r] = ["g1", "c0", "t0", "r1"].map(|n| frame(w.get(n)));
    let cap = Pending {
        rows: 1,
        bytes: t.len().max(r.len()) as u64,
    };
    let no_byte = Pending {
        bytes: t.len() as u64 - 1,
        ..cap
    };
    assert_eq!(peer(&mut s, &[&t], no_byte).slots, [None]);
    let p = peer(&mut s, &[&t, &r, &g, &c, &r], cap);
    assert_eq!(
        p.slots,
        [
            Some(Response::New(State::Parked)),
            None,
            Some(Response::New(State::Admitted)),
            Some(Response::New(State::Admitted)),
            Some(Response::New(State::Parked))
        ]
    );
    assert_eq!(
        p.commit
            .unwrap()
            .admissions
            .into_iter()
            .map(|a| a.id)
            .collect::<Vec<_>>(),
        ["g1", "c0", "t0"].map(|n| w.id(n))
    );
    assert_eq!(
        s.pending_usage().unwrap(),
        Pending {
            rows: 1,
            bytes: r.len() as u64
        }
    );
    let one = PeerFrame {
        wire: &r,
        received: None,
    };
    let report = s
        .deliver_peer_slice(
            &[one, one],
            cap,
            DeliverySliceLimits {
                time: std::time::Duration::ZERO,
                ..Default::default()
            },
            &|| None,
        )
        .unwrap();
    assert_eq!(report.consumed, 1);
    assert_eq!(report.slots, [Some(Response::Duplicate(State::Parked))]);
}

#[test]
fn peer_times_survive_promotion() {
    let w = World::build();
    for stamp in [None, Some(0), Some(u64::MAX)] {
        let (dir, mut s) = open(100);
        let [g, c, t] = ["g1", "c0", "t0"].map(|n| frame(w.get(n)));
        for (wire, received) in [
            (&t, stamp),
            (&t, Some(7)),
            (&g, stamp),
            (&c, stamp),
            (&t, Some(8)),
        ] {
            s.deliver_peer_slice(
                &[PeerFrame { wire, received }],
                Pending::PEER_LIMITS,
                Default::default(),
                &|| Some(42),
            )
            .unwrap();
        }
        s.close().unwrap();
        let s = Store::open(&dir.0, repo("R1"), Options::default(), &|| Some(42)).unwrap();
        for name in ["g1", "c0", "t0"] {
            assert_eq!(
                s.reader().at_cut(|v| v.received(w.id(name))).unwrap(),
                stamp
            );
        }
    }
}

#[test]
fn permanent_rejection_all_orders() {
    let w = World::build();
    let [g, c, t, bad] = ["g1", "c0", "t0", "s9"].map(|n| frame(w.get(n)));
    for order in [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ] {
        let (_dir, mut s) = open(100);
        s.deliver_batch(&[&g, &c, &t, &bad], &|| None).unwrap();
        assert!(matches!(
            s.state(&w.id("s9")).unwrap(),
            Some(State::Rejected(_))
        ));
        let cap = Pending {
            rows: 1,
            bytes: bad.len() as u64,
        };
        assert_eq!(s.pending_usage().unwrap(), cap);
        let names = ["m1", "tm", "tX"];
        let frames = names.map(|n| frame(w.get(n)));
        let mut left = 3;
        for pass in 0..3 {
            let batch = order
                .iter()
                .map(|&i| frames[i].as_slice())
                .collect::<Vec<_>>();
            let report = peer(&mut s, &batch, cap);
            let holes = report.slots.iter().filter(|slot| slot.is_none()).count();
            assert!(holes < left);
            // m1 has height 2. Both text ops have height 3.
            let canonical = if w.id("tm") < w.id("tX") {
                [0, 1, 2]
            } else {
                [0, 2, 1]
            };
            if pass == 0 && order == canonical {
                assert_eq!(holes, 0);
            }
            left = holes;
            if left == 0 {
                break;
            }
        }
        assert_eq!(left, 0);
        for name in names {
            assert_eq!(s.state(&w.id(name)).unwrap(), Some(State::Admitted));
        }
    }
}

mod refusals;
