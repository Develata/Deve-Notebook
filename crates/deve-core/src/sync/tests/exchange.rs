use super::*;

mod boundaries;
mod checks;
use crate::support::seed;
use deve_ledger::{Rejection, State, encode, op_id, sign_op};
use deve_model::{IntentId, Op, Payload};

#[test]
fn parked_rights_precede_reply() {
    use deve_ledger::store::{PeerFrame, Pending};
    struct UnusedSigner;
    impl crate::DeviceSigner for UnusedSigner {
        fn public_key(&self) -> deve_model::SignerKey {
            unreachable!()
        }
        fn sign_op_body(&self, _: &[u8]) -> std::result::Result<[u8; 64], crate::DeviceSignError> {
            unreachable!()
        }
    }
    let (dir, store) = create(Default::default());
    let mut engine = crate::Engine::new(
        store,
        dir.path(),
        0,
        Box::new(UnusedSigner),
        Box::new(|| None),
    )
    .unwrap();
    let (tx, rx) = std::sync::mpsc::sync_channel(1);
    engine.watch_rights(move || tx.try_send(()).unwrap());
    let w = World::build();
    for (name, admission) in [("rv1", false), ("g1", true)] {
        let op = w.get(name);
        let wire = deve_ledger::encode_frame(&op.body, &op.signature);
        let report = engine
            .deliver_peer_slice(
                &[PeerFrame {
                    wire: &wire,
                    received: None,
                }],
                Pending::PEER_LIMITS,
                Default::default(),
            )
            .unwrap();
        assert_eq!(report.commit.is_some(), admission);
        rx.try_recv().unwrap();
        assert_eq!(
            engine
                .waiting_revocations(w.id("g1"))
                .unwrap()
                .unwrap()
                .is_empty(),
            admission
        );
    }
}

fn wire(op: &Op) -> (OpId, Vec<u8>) {
    let body = encode(op);
    (
        op_id(&body),
        encode_frame(&body, &sign_op(&seed("D1"), &body)),
    )
}

// Drive a bounded writer prefix until the in-process page is recorded.
// These closed exchanges must never claim a withheld slot.
fn receive(store: &mut Store, batch: &[&[u8]], time: Option<u64>) -> store::Result<Vec<Response>> {
    let frames = batch
        .iter()
        .map(|wire| store::PeerFrame {
            wire,
            received: time,
        })
        .collect::<Vec<_>>();
    let mut out = Vec::new();
    for _ in 0..frames.len() {
        if out.len() == frames.len() {
            break;
        }
        let slice = store.deliver_peer_slice(
            &frames[out.len()..],
            store::Pending {
                rows: 4,
                bytes: 32 << 10,
            },
            Default::default(),
            &|| Some(2),
        )?;
        assert!(slice.consumed > 0);
        out.extend(
            slice
                .slots
                .into_iter()
                .map(|r| r.expect("unexpected deferral")),
        );
    }
    assert_eq!(out.len(), frames.len());
    Ok(out)
}

fn send(plan: Plan<'_>, receiver: &mut Store) -> Done {
    plan.exchange(|batch| receive(receiver, batch, Some(2)), |_| true)
        .unwrap()
        .unwrap()
}

fn open(dir: &TempDir, versions: &[u16]) -> Store {
    Store::open(
        dir.path(),
        repo("R1"),
        Options {
            simulated: versions,
            ..Default::default()
        },
        &|| Some(2),
    )
    .unwrap()
}

fn maxima(store: &Store) -> Frontier {
    let cut = capture(store, 1);
    cut.reader
        .at_cut(|v| required(v.maximal_l(&cut.heads)?))
        .unwrap()
}

fn equal(a: &Store, b: &Store) {
    assert_eq!(maxima(a), maxima(b));
    let left = a.ops().unwrap();
    assert_eq!(left, b.ops().unwrap());
    for (id, state) in left {
        assert_eq!(state, State::Admitted);
        assert_eq!(
            a.op(&id).unwrap().unwrap().author,
            b.op(&id).unwrap().unwrap().author
        );
        assert_eq!(
            a.kept_signature(&id).unwrap(),
            b.kept_signature(&id).unwrap()
        );
    }
}

#[test]
fn interrupt_every_page_and_reopen_either_end() {
    let w = World::build();
    for stop in 0..6 {
        let (da, mut a) = create(Default::default());
        let (db, mut b) = create(Default::default());
        put(&mut a, &w, &["g1", "c0", "t0", "tX", "g7", "AN3"]);
        put(&mut b, &w, &["g2", "g4"]);
        let first = capture(&a, 1);
        let sink = capture(&b, 1);
        let plan = first.plan(&sink).unwrap();
        assert_eq!(plan.pages().len(), 6);
        assert!(
            plan.exchange(|batch| receive(&mut b, batch, Some(2)), |i| i != stop)
                .unwrap()
                .is_none()
        );
        for turn in 0..=8 {
            if (stop + turn) % 2 == 0 {
                a.close().unwrap();
                a = open(&da, &[])
            } else {
                b.close().unwrap();
                b = open(&db, &[])
            }
            let ca = capture(&a, 1);
            let cb = capture(&b, 1);
            let mut changed = false;
            for (source, receiver, dest) in [(&ca, &cb, &mut b), (&cb, &ca, &mut a)] {
                let plan = source.plan(receiver).unwrap();
                let before = dest.ops().unwrap().len();
                let sent = std::cell::Cell::new(false);
                let end = plan
                    .exchange(
                        |batch| {
                            sent.set(true);
                            receive(dest, batch, Some(3))
                        },
                        |_| !sent.get(),
                    )
                    .unwrap();
                if sent.get() {
                    assert!(end.is_none() && dest.ops().unwrap().len() > before);
                    changed = true;
                } else {
                    assert_eq!(end.unwrap().head_gap, Some(false));
                }
            }
            if !changed {
                break;
            }
            assert!(turn < 8);
        }
        a.close().unwrap();
        b.close().unwrap();
        let a = open(&da, &[]);
        let b = open(&db, &[]);
        assert_eq!(a.ops().unwrap().len(), 8);
        equal(&a, &b);
    }
}

#[test]
fn a5_minimal_false_positive_and_checked_suffix() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (_db, mut b) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0", "tX"]);
    put(&mut b, &w, &["g1", "c0", "g2"]);
    let source = capture(&a, 1);
    let receiver = capture(&b, 1);
    let plan = source
        .ordered(
            &receiver,
            source.compare(&receiver).unwrap(),
            Some(&[]),
            |id| Some(id == w.id("t0")),
        )
        .unwrap();
    let parent = plan
        .pages()
        .iter()
        .position(|p| p.slots[0].id == w.id("t0"))
        .unwrap();
    assert_eq!(plan.pages()[parent].mode, Mode::Exact);
    assert_eq!(plan.requests(parent).unwrap()[0].id, w.id("t0"));
    assert_eq!(plan.pages()[parent + 1].mode, Mode::Direct);
    let done = send(plan, &mut b);
    assert!(done.states.admitted && !done.states.parked);
    put(&mut a, &w, &["g7", "AN3"]);
    let next = done.follow().unwrap().unwrap();
    assert_eq!(next.pages().len(), 2);
    assert!(next.pages().iter().all(|p| p.mode == Mode::Exact));
    assert!(send(next, &mut b).follow().unwrap().is_none());
    let old = capture(&a, 1);
    let empty = capture(&b, 1);
    put(&mut a, &w, &["g4"]);
    let fresh = capture(&a, 1);
    assert!(
        fresh
            .plan(&empty)
            .unwrap()
            .exchange(
                |batch| Ok(vec![Response::New(State::Admitted); batch.len()]),
                |_| true
            )
            .is_err()
    );
    assert!(!old.contains(w.id("g4")).unwrap());
}

#[test]
fn upgrade_all_peers_including_isolated_and_opaque() {
    let w = World::build();
    let (_da, mut a) = create(Options {
        simulated: &[2, 3],
        ..Default::default()
    });
    let (db, mut b) = create(Default::default());
    let (_dc, mut other) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    put(&mut a, &w, &["g1", "c0", "t0", "n5"]);
    put(&mut other, &w, &["g1", "c0", "t0", "n2"]);
    put(&mut b, &w, &["g1", "c0", "t0", "n3"]);
    let mut child = w.get("tX").op.clone();
    child.parents = [w.id("n5")].into();
    child.rules = 3;
    let (h3, frame) = wire(&child);
    assert_eq!(
        a.deliver(&frame, &|| None).unwrap(),
        Response::New(State::Admitted)
    );
    let ca = capture(&a, 2);
    let cb = capture(&b, 2);
    let plan = ca.plan(&cb).unwrap();
    assert_eq!(plan.skipped(), &BTreeSet::from([2, 3]));
    assert_eq!(send(plan, &mut b).head_gap, Some(true));
    b.close().unwrap();
    let mut b = open(&db, &[2]);
    assert_eq!(b.state(&w.id("n3")).unwrap(), Some(State::Parked));
    send(capture(&other, 2).plan(&capture(&b, 2)).unwrap(), &mut b);
    assert_eq!(
        b.state(&w.id("n3")).unwrap(),
        Some(State::Rejected(Rejection::RulesVersionRegression))
    );
    assert_eq!(b.state(&w.id("n5")).unwrap(), None);
    let upgraded = capture(&b, 2);
    let plan = ca
        .ordered(&upgraded, ca.compare(&upgraded).unwrap(), None, |_| {
            Some(true)
        })
        .unwrap();
    assert_eq!(plan.skipped(), &BTreeSet::from([3]));
    assert_eq!(send(plan, &mut b).head_gap, Some(true));
    assert_eq!(b.state(&w.id("n5")).unwrap(), Some(State::Admitted));
    assert_eq!(b.state(&h3).unwrap(), None);
}

// A unary repository history, so no other target head can shorten the search.
fn chain(store: &mut Store, w: &World, n: usize, padding: usize) -> Vec<OpId> {
    put(store, w, &["g1"]);
    let mut ids = vec![w.id("g1")];
    let mut batch = Vec::new();
    for i in 1..n {
        let mut op = w.get("AN3").op.clone();
        op.auth_deps = [*ids.last().unwrap()].into();
        op.intent = IntentId::from_u64(1000 + i as u64);
        let Payload::Anchor(anchor) = &mut op.payload else {
            unreachable!()
        };
        anchor.message = "m".repeat(padding);
        let (id, frame) = wire(&op);
        batch.push(frame);
        ids.push(id);
        if batch.len() == 256 || i + 1 == n {
            let replies = store
                .deliver_batch(
                    &batch.iter().map(Vec::as_slice).collect::<Vec<_>>(),
                    &|| Some(1),
                )
                .unwrap();
            assert!(replies.iter().all(|r| *r == Response::New(State::Admitted)));
            batch.clear();
        }
    }
    ids
}

#[test]
fn empty_answers_can_repeat_forever() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (db, mut b) = create(Default::default());
    let ids = chain(&mut a, &w, 8, 0);
    chain(&mut b, &w, 3, 0);
    for _ in 0..3 {
        let ca = capture(&a, 1);
        let cb = capture(&b, 1);
        let s = ca.compare(&cb).unwrap();
        assert_eq!(s.common, Frontier::from([ids[0]]));
        assert_eq!(s.probes, 3);
        let plan = ca.ordered(&cb, s, None, |_| Some(true)).unwrap();
        assert_eq!(plan.pages()[0].slots[0].id, ids[1]);
        assert!(
            plan.exchange(|_| panic!("unexpected original"), |_| false)
                .unwrap()
                .is_none()
        );
        b.close().unwrap();
        b = open(&db, &[]);
        assert_eq!(b.ops().unwrap().len(), 3);
    }
}

#[test]
#[ignore = "release only: both old transfer limits"]
fn sync_large_originals() {
    let w = World::build();
    let (_da, mut a) = create(Default::default());
    let (db, mut b) = create(Default::default());
    // The testkit shadow oracle replays the full past for each admission.
    // Check the resumed transfer against the source ledger instead.
    a.set_shadow_oracle(false);
    b.set_shadow_oracle(false);
    let ids = chain(&mut a, &w, 16_386, 1024);
    let ca = capture(&a, 256);
    let cb = capture(&b, 256);
    let plan = ca.plan(&cb).unwrap();
    assert_eq!(plan.totals().0, ids.len());
    assert!(plan.totals().1 > 16 << 20);
    assert!(
        plan.exchange(|batch| receive(&mut b, batch, None), |i| i < 31)
            .unwrap()
            .is_none()
    );
    b.close().unwrap();
    let mut b = open(&db, &[]);
    b.set_shadow_oracle(false);
    assert_eq!(b.ops().unwrap().len(), 8192);
    let resumed = capture(&b, 256);
    let done = send(ca.plan(&resumed).unwrap(), &mut b);
    assert_eq!(done.head_gap, Some(false));
    b.close().unwrap();
    let mut b = open(&db, &[]);
    b.set_shadow_oracle(false);
    assert_eq!(a.ops().unwrap(), b.ops().unwrap());
    assert_eq!(maxima(&a), maxima(&b));
}

#[test]
fn isolated_supported_head_and_local_hold() {
    let w = World::build();
    let (_dir, mut a) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    let (_other, mut b) = create(Options {
        simulated: &[2],
        ..Default::default()
    });
    put(&mut a, &w, &["g1", "c0", "t0", "n5"]);
    send(capture(&a, 2).plan(&capture(&b, 2)).unwrap(), &mut b);
    equal(&a, &b);
    let (_limited, mut limited) = create(Options {
        limits: store::Limits::uniform(3),
        simulated: &[2],
        ..Default::default()
    });
    let source = capture(&a, 2);
    let target = capture(&limited, 2);
    let done = send(source.plan(&target).unwrap(), &mut limited);
    assert!(done.states.held);
    assert_eq!(done.head_gap, Some(true));
    let held = capture(&limited, 2);
    let retry = source
        .ordered(&held, source.compare(&held).unwrap(), None, |_| Some(true))
        .unwrap();
    assert!(
        retry
            .pages()
            .iter()
            .enumerate()
            .all(|(i, _)| retry.requests(i).unwrap().is_empty())
    );
}

#[test]
fn rebuilt_cut_at_zero_and_overflowing_exceptions() {
    let w = World::build();
    let (dir, mut a) = create(Default::default());
    put(&mut a, &w, &["g1", "c0", "t0"]);
    let old = capture(&a, 256);
    a.close().unwrap();
    Store::recover_derived(dir.path(), repo("R1"), Default::default()).unwrap();
    let a = open(&dir, &[]);
    let fresh = capture(&a, 256);
    assert_eq!(fresh.position.number, 0);
    assert_ne!(old.position.generation, fresh.position.generation);
    assert_eq!(old.heads, fresh.heads);
    assert!(matches!(
        suffix::read(&fresh.reader, old.position, &fresh.reader, old.limits),
        Err(Error::Reset)
    ));

    let (_other, mut b) = create(Default::default());
    let mut ids = Vec::new();
    for i in 0..257 {
        let mut op = w.get("tX").op.clone();
        op.intent = IntentId::from_u64(50_000 + i);
        let (id, frame) = wire(&op);
        ids.push((id, frame));
    }
    for chunk in ids.chunks(256) {
        let responses = b
            .deliver_batch(
                &chunk.iter().map(|(_, f)| f.as_slice()).collect::<Vec<_>>(),
                &|| None,
            )
            .unwrap();
        assert!(responses.iter().all(|r| *r == Response::New(State::Parked)));
    }
    let pending = capture(&b, 256);
    assert_eq!(pending.pending.as_ref().unwrap().len(), 257);
    assert!(pending.heads.is_empty());
    assert_eq!(
        send(fresh.plan(&pending).unwrap(), &mut b).head_gap,
        Some(false)
    );
    let wide = capture(&b, 256);
    assert_eq!(wide.heads.len(), 259);
    assert_eq!(wide.compare(&wide).unwrap().sent_heads, 0);
    let search = wide.compare(&fresh).unwrap();
    assert_eq!(search.sent_heads, 257);
    // The FIFO can expand t0 outright. Its dependency is an equal tree
    // head, so t0 itself remains an unprobed extra in D.
    assert_eq!(search.residual.len(), 258);
    assert_eq!(search.residual[0].1, w.id("t0"));
    assert_eq!(search.probes, 0);
}
