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
    let parent = seed(&w, &mut s, m);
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
                &[parent],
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
    default_slices();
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

fn seed(w: &World, s: &mut Store, m: usize) -> OpId {
    s.set_shadow_oracle(false);
    for name in ["g1", "c0"] {
        s.deliver(&frame(w.get(name)), &|| None).unwrap();
    }
    let mut tip: Option<OpId> = None;
    for start in (0..m).step_by(256) {
        let mut batch = Vec::new();
        for i in start..m.min(start + 256) {
            let auth = if tip.is_none() {
                std::slice::from_ref(&w.get("c0").id)
            } else {
                &[]
            };
            let op = text_op(
                w,
                "c0",
                insert(0, "a"),
                tip.as_slice(),
                auth,
                7000 + i as u64,
            );
            tip = Some(op.id);
            batch.push(frame(&op));
        }
        let wires: Vec<_> = batch.iter().map(Vec::as_slice).collect();
        assert_eq!(
            s.deliver_batch(&wires, &|| None).unwrap(),
            vec![Response::New(State::Admitted); wires.len()]
        );
    }
    tip.unwrap()
}

fn default_slices() {
    const EVENTS: usize = 4096;
    let w = World::build();
    let dir = Directory::new();
    let options = Options {
        replica_budget: u64::MAX,
        ..Default::default()
    };
    let mut s = Store::create(&dir.0, &descriptor(), repo("R1"), options, &|| None).unwrap();
    let tip = seed(&w, &mut s, EVENTS);
    s.close().unwrap();
    let bad: Vec<_> = (0..32)
        .map(|i| {
            frame(&text_op(
                &w,
                "c0",
                insert(1 << 20, "z"),
                &[tip],
                &[],
                90_000 + i,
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
    for budget in [u64::MAX, 0] {
        let mut s = Store::open(
            &dir.0,
            repo("R1"),
            Options {
                replica_budget: budget,
                ..options
            },
            &|| None,
        )
        .unwrap();
        s.set_shadow_oracle(false);
        s.set_a3_counting(true);
        let mut at = 0;
        let mut slices = 0;
        let (_, hooks) = deve_ledger::store::with_hook_counts(|| {
            for _ in 0..input.len() {
                let r = s
                    .deliver_peer_slice(
                        &input[at..],
                        Pending::default(),
                        DeliverySliceLimits::default(),
                        &|| None,
                    )
                    .unwrap();
                assert!(r.consumed > 0);
                assert_eq!(r.slots, vec![None; r.consumed]);
                if at == 0 {
                    assert_eq!(r.consumed, 1, "cold load must end the default slice");
                }
                slices += 1;
                at += r.consumed;
                if at == input.len() {
                    break;
                }
            }
        });
        assert_eq!(at, input.len());
        let loads = if budget == 0 { slices } else { 1 };
        eprintln!(
            "default budget {budget}: {slices} slices, {} rows",
            hooks.crash_row
        );
        assert_eq!(hooks.observations_load, loads);
        assert_eq!(s.take_a3_counters().replica_load_frames, hooks.crash_row);
        assert_eq!(hooks.crash_row, loads * EVENTS as u64);
        s.close().unwrap();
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

struct Side {
    store: Store,
    dir: Directory,
    signals: Arc<AtomicUsize>,
}

impl Side {
    fn listen(mut store: Store, dir: Directory) -> Self {
        let signals = Arc::new(AtomicUsize::new(0));
        let count = signals.clone();
        store.watch_rights(move || {
            count.fetch_add(1, Ordering::SeqCst);
        });
        Self {
            store,
            dir,
            signals,
        }
    }

    fn new(options: Options<'_>) -> Self {
        let dir = Directory::new();
        Self::listen(
            Store::create(&dir.0, &descriptor(), repo("R1"), options, &|| None).unwrap(),
            dir,
        )
    }

    fn reopen(self, options: Options<'_>) -> Self {
        self.store.close().unwrap();
        Self::listen(
            Store::open(&self.dir.0, repo("R1"), options, &|| None).unwrap(),
            self.dir,
        )
    }

    fn check(&self, other: &Self) {
        let (a, b) = (&self.store, &other.store);
        for s in [a, b] {
            s.test_check_hot().unwrap();
        }
        // Only extra cold loads can trail the ordinary LRU. Both stores
        // independently checked the charge and replay of every entry.
        let hot = a.test_hot();
        let ordinary = b.test_hot();
        assert!(hot.starts_with(&ordinary), "{hot:?} vs {ordinary:?}");
        assert_eq!(a.snapshot().unwrap(), b.snapshot().unwrap());
        assert_eq!(a.pending_usage().unwrap(), b.pending_usage().unwrap());
        assert_eq!(
            self.signals.swap(0, Ordering::SeqCst),
            other.signals.swap(0, Ordering::SeqCst)
        );
        // Includes receive times even for non-admissions.
        for table in TABLES {
            assert_eq!(
                a.table_rows(table).unwrap(),
                b.table_rows(table).unwrap(),
                "{table}"
            );
        }
    }

    fn slice(
        &mut self,
        other: &mut Self,
        wires: &[Vec<u8>],
        cap: Pending,
    ) -> Vec<Option<Response>> {
        let frames: Vec<_> = wires
            .iter()
            .enumerate()
            .map(|(i, wire)| PeerFrame {
                wire,
                received: (i % 3 != 0).then_some(100 + i as u64),
            })
            .collect();
        let run = |store: &mut Store, input: &[PeerFrame<'_>]| {
            let r = store
                .deliver_peer_slice(
                    input,
                    cap,
                    DeliverySliceLimits {
                        time: std::time::Duration::MAX,
                        ..Default::default()
                    },
                    &|| Some(42),
                )
                .unwrap();
            assert_eq!(r.consumed, input.len());
            r
        };
        let got = run(&mut self.store, &frames);
        let kept: Vec<_> = frames
            .iter()
            .zip(&got.slots)
            .filter_map(|(&input, slot)| slot.is_some().then_some(input))
            .collect();
        let want = run(&mut other.store, &kept);
        let expected: Vec<_> = got.slots.iter().copied().filter(Option::is_some).collect();
        assert_eq!(want.slots, expected);
        assert_eq!(got.commit, want.commit);
        self.check(other);
        got.slots
    }
}

#[test]
fn withholding_matches_omission() {
    use deve_model::IntentKey;
    let w = World::build();
    let mut rng = Rng::new(711);
    let root = |doc, edit, id| text_op(&w, doc, edit, &[], &[w.id(doc)], id);
    let parent = root("c0", insert(0, "p"), 8000);
    let child = text_op(&w, "c0", insert(1, "c"), &[parent.id], &[], 8001);
    let fork = text_op(&w, "c0", insert(1, "f"), &[parent.id], &[], 8002);
    let target = IntentKey {
        author: fork.op.author,
        intent: fork.op.intent,
    };
    let undo = text_op(
        &w,
        "c0",
        Payload::Undo { target },
        &[child.id, fork.id],
        &[],
        8003,
    );
    let held = root("m1", insert(0, &"a".repeat(32)), 8004);
    let bad = |id| frame(&root("c0", insert(99, "b"), id));
    let over = |id| frame(&root("c0", insert(0, &"z".repeat(100)), id));
    let admitted = Some(Response::New(State::Admitted));
    for budget in [0, 3500, 7000, 16000, u64::MAX] {
        let mut options = Options {
            limits: Limits::uniform(32),
            replica_budget: budget,
            // Identical generations make even the raw delivery rows comparable.
            entropy: |bytes| {
                bytes.fill(42);
                Ok(())
            },
            ..Default::default()
        };
        let (mut actual, mut omitted) = (Side::new(options), Side::new(options));
        let setup = ["g1", "c0", "m1"].map(|name| frame(w.get(name)));
        assert_eq!(
            actual.slice(&mut omitted, &setup, Pending::default()),
            [admitted; 3]
        );

        // Three kept non-admissions fill the pool. The parent wakes
        // the child, freeing one row for another kept rejection.
        let mixed = [
            frame(&child),
            frame(&root("c0", insert(99, &"b".repeat(32)), 8005)),
            frame(&held),
            over(8006),
            frame(&parent),
            bad(8007),
            frame(&fork),
            over(8008),
            frame(&undo),
            bad(8009),
        ];
        let slots = actual.slice(
            &mut omitted,
            &mixed,
            Pending {
                rows: 3,
                bytes: u64::MAX,
            },
        );
        assert_eq!(slots[0], Some(Response::New(State::Parked)));
        for i in [1, 5] {
            assert!(matches!(slots[i], Some(Response::New(State::Rejected(_)))));
        }
        assert_eq!(
            slots[2],
            Some(Response::New(State::Held(Hold::CapacityExceeded)))
        );
        for i in [3, 7, 9] {
            assert_eq!(slots[i], None);
        }
        for i in [4, 6, 8] {
            assert_eq!(slots[i], admitted);
        }
        assert_eq!(
            actual.store.state(&child.id).unwrap(),
            Some(State::Admitted)
        );
        assert_eq!(
            actual.store.text(&node(&w, "c0")).unwrap().as_deref(),
            Some("pc")
        );

        options.limits = Limits::uniform(64);
        for turn in 0..24 {
            if turn % 8 == 0 {
                actual = actual.reopen(options);
                omitted = omitted.reopen(options);
                actual.check(&omitted);
                assert_eq!(actual.store.state(&held.id).unwrap(), Some(State::Admitted));
            }
            let mut frames = Vec::new();
            if turn == 4 {
                frames.push(frame(w.get("g2")));
            }
            let last = rng.below(6);
            for i in 0..=last {
                let doc = ["c0", "m1"][rng.below(2)];
                let edit = if i != last && rng.below(3) == 0 {
                    insert(0, "a")
                } else if rng.below(2) == 0 {
                    insert(99, "b")
                } else {
                    insert(0, &"x".repeat(100))
                };
                frames.push(frame(&root(doc, edit, 10_000 + turn * 10 + i as u64)));
            }
            let usage = actual.store.pending_usage().unwrap();
            let cap = match turn % 4 {
                0 => Pending::default(),
                1 => Pending {
                    rows: usage.rows + 1,
                    bytes: u64::MAX,
                },
                2 => Pending {
                    rows: u64::MAX,
                    bytes: usage.bytes + bad(9000).len() as u64,
                },
                _ => Pending::PEER_LIMITS,
            };
            actual.slice(&mut omitted, &frames, cap);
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
