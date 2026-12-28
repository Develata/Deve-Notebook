use super::*;
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

/// Frames read to load replicas while a slice of `n` rejected edits of one
/// document with `m` admitted edits is refused for want of room, against the
/// same slice with room. A budget that would hold the document is given.
fn load_work(m: usize, n: usize, cap: Pending, warm: bool, over: bool) -> (u64, usize) {
    let w = World::build();
    let dir = Directory::new();
    let options = Options {
        replica_budget: u64::MAX,
        limits: if over {
            Limits::uniform(m as u64 + 1)
        } else {
            Limits::default()
        },
        ..Default::default()
    };
    let mut s = Store::create(&dir.0, &descriptor(), repo("R1"), options, &|| None).unwrap();
    for name in ["g1", "c0"] {
        s.deliver(&frame(w.get(name)), &|| None).unwrap();
    }
    let mut parent = None;
    for i in 0..m {
        let op = match parent {
            None => text_op(
                &w,
                "c0",
                insert(0, "a"),
                &[],
                &[w.id("c0")],
                7000 + i as u64,
            ),
            Some(p) => text_op(&w, "c0", insert(0, "a"), &[p], &[], 7000 + i as u64),
        };
        assert_eq!(
            s.deliver(&frame(&op), &|| None).unwrap(),
            Response::New(State::Admitted)
        );
        parent = Some(op.id);
    }
    if !warm {
        s.close().unwrap();
        s = Store::open(&dir.0, repo("R1"), options, &|| None).unwrap();
    }
    let bad: Vec<_> = (0..n)
        .map(|i| {
            let payload = if over {
                insert(0, "a")
            } else {
                insert(1 << 20, "a")
            };
            frame(&text_op(
                &w,
                "c0",
                payload,
                &[parent.unwrap()],
                &[],
                90_000 + i as u64,
            ))
        })
        .collect();
    let input: Vec<_> = bad
        .iter()
        .map(|wire| PeerFrame {
            wire,
            received: None,
        })
        .collect();
    let limits = DeliverySliceLimits {
        time: std::time::Duration::MAX,
        ..Default::default()
    };
    s.set_a3_counting(true);
    let mut measure = |resident: bool| {
        let (r, hooks) = deve_ledger::store::with_hook_counts(|| {
            s.deliver_peer_slice(&input, cap, limits, &|| None).unwrap()
        });
        assert_eq!(r.consumed, n);
        if over && cap == Pending::default() {
            assert_eq!(hooks.judgment_kernel, 0, "withheld before kernel dispatch");
        }
        assert_eq!(hooks.observations_load, u64::from(!resident));
        let counters = s.take_a3_counters();
        assert_eq!(counters.replica_load_frames, hooks.crash_row);
        let withheld = r.slots.iter().filter(|x| x.is_none()).count();
        (hooks.crash_row, withheld)
    };
    let reading = measure(warm);
    if cap == Pending::default() {
        assert_eq!(measure(true), (0, n));
    }
    reading
}

#[test]
fn refusals_reload() {
    let mut readings = Vec::new();
    for (warm, over) in [(false, false), (true, false), (false, true), (true, true)] {
        let full = load_work(200, 50, Pending::default(), warm, over);
        let room = load_work(200, 50, Pending::PEER_LIMITS, warm, over);
        eprintln!("warm {warm} over-capacity {over}: full pool {full:?}, room {room:?}");
        readings.push((warm, full, room));
    }
    for (warm, full, room) in readings {
        let rows = if warm { 0 } else { 200 };
        assert_eq!(room, (rows, 0));
        assert_eq!(full, (rows, 50));
    }
}

const TABLES: &[&str] = &[
    "requests",
    "request_chunks",
    "rejected_seen",
    "claim_ops",
    "heights",
    "history_order",
    "intents",
    "meta",
    "ops",
    "dag_log",
    "pending_frames",
    "aliases",
    "docs",
    "waiting",
    "grants_by_grantee",
    "revocations_by_grant",
    "control_levels",
    "heads",
    "counters",
    "reach_L_op",
    "reach_R_op",
    "reach_L_node",
    "reach_R_node",
    "reach_L_chain",
    "reach_R_chain",
    "reach_L_revoke",
    "delivery",
];

fn twin(budget: u64) -> (Directory, Store, Arc<AtomicUsize>) {
    let dir = Directory::new();
    let options = Options {
        limits: Limits::uniform(32),
        replica_budget: budget,
        // Identical generations make even the raw delivery rows comparable.
        entropy: |bytes| {
            bytes.fill(42);
            Ok(())
        },
        ..Default::default()
    };
    let mut store = Store::create(&dir.0, &descriptor(), repo("R1"), options, &|| None).unwrap();
    let signals = Arc::new(AtomicUsize::new(0));
    let count = signals.clone();
    store.watch_rights(move || {
        count.fetch_add(1, Ordering::SeqCst);
    });
    (dir, store, signals)
}

#[test]
fn withholding_matches_omission() {
    let w = World::build();
    let mut rng = Rng::new(711);
    for budget in [0, 7000, u64::MAX] {
        let (_a, mut actual, signals) = twin(budget);
        let (_b, mut omitted, expected) = twin(budget);
        let cap = Pending::default();
        let setup = ["g1", "c0", "m1"].map(|name| frame(w.get(name)));
        let setup = setup.each_ref().map(Vec::as_slice);
        for store in [&mut actual, &mut omitted] {
            assert_eq!(
                peer(store, &setup, cap).slots,
                vec![Some(Response::New(State::Admitted)); 3]
            );
        }
        for turn in 0..24 {
            let mut frames = Vec::new();
            let mut keep = Vec::new();
            if turn == 4 {
                frames.push(frame(w.get("g2")));
                keep.push(true);
            }
            // End every slice on a refusal. Earlier slots can touch either
            // document, including a first admission after a cold refusal.
            let last = rng.below(6);
            for i in 0..=last {
                let doc = ["c0", "m1"][rng.below(2)];
                let admit = i != last && rng.below(3) == 0;
                let edit = if admit {
                    insert(0, "a")
                } else if rng.below(2) == 0 {
                    insert(99, "b")
                } else {
                    insert(0, "abcdefghijklmnopqrstuvwxyz012345")
                };
                let op = text_op(
                    &w,
                    doc,
                    edit,
                    &[],
                    &[w.id(doc)],
                    10_000 + turn * 10 + i as u64,
                );
                frames.push(frame(&op));
                keep.push(admit);
            }
            let all: Vec<_> = frames.iter().map(Vec::as_slice).collect();
            let kept: Vec<_> = all
                .iter()
                .zip(&keep)
                .filter_map(|(&f, &k)| k.then_some(f))
                .collect();
            let got = peer(&mut actual, &all, cap);
            let want = peer(&mut omitted, &kept, cap);
            assert_eq!(
                got.slots,
                keep.iter()
                    .map(|k| k.then_some(Response::New(State::Admitted)))
                    .collect::<Vec<_>>()
            );
            assert_eq!(got.commit, want.commit);
            assert_eq!(
                signals.swap(0, Ordering::SeqCst),
                expected.swap(0, Ordering::SeqCst)
            );
            assert_eq!(
                actual.pending_usage().unwrap(),
                omitted.pending_usage().unwrap()
            );
            assert!(
                actual.test_hot().starts_with(&omitted.test_hot()),
                "turn {turn}"
            );
            actual.test_check_hot().unwrap();
            omitted.test_check_hot().unwrap();
            for table in TABLES {
                assert_eq!(
                    actual.table_rows(table).unwrap(),
                    omitted.table_rows(table).unwrap(),
                    "{table}"
                );
            }
        }
    }
}

#[test]
fn refused_moves_need_no_tree_reload() {
    let w = World::build();
    let (_dir, mut store) = open(100);
    for name in ["g1", "c0"] {
        store.deliver(&frame(w.get(name)), &|| None).unwrap();
    }
    let mut op = w.get("m9").op.clone();
    op.parents = [w.id("c0")].into();
    let bad = frame(&signed(op, "D1"));
    let good = frame(w.get("m1"));
    let (_, hooks) = deve_ledger::store::with_hook_counts(|| {
        let cap = Pending::default();
        assert_eq!(
            peer(&mut store, &[bad.as_slice(); 50], cap).slots,
            vec![None; 50]
        );
        assert_eq!(
            peer(&mut store, &[&good], cap).slots,
            [Some(Response::New(State::Admitted))]
        );
    });
    assert_eq!(hooks.crash_row, 0);
    store.test_check_hot().unwrap();
}
