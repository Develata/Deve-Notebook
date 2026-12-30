//! Two incomplete providers, one exact historical read and the raw v1 counterexample.
use super::*;
use deve_core::{ReadError, Scope};
use deve_ledger::{
    Error, Response,
    store::{DeliverySliceLimits, PeerFrame, Pending},
};
use deve_model::{Frontier, Payload};
use std::{num::NonZeroUsize, time::Duration};

fn get(e: &Engine, id: OpId) -> Vec<u8> {
    let wire = e
        .test_reader()
        .at_cut(|c| c.original(id, <[u8]>::to_vec))
        .unwrap()
        .unwrap();
    assert_eq!(fixture::id(&wire), id);
    wire
}

fn deliver(e: &mut Engine, raw: &[Vec<u8>]) -> Vec<Response> {
    let frames: Vec<_> = raw
        .iter()
        .map(|wire| PeerFrame {
            wire,
            received: None,
        })
        .collect();
    let limits = DeliverySliceLimits {
        frames: raw.len(),
        time: Duration::MAX,
        ..Default::default()
    };
    let answer = e
        .deliver_peer_slice(&frames, Pending::PEER_LIMITS, limits)
        .unwrap();
    assert_eq!(answer.consumed, raw.len());
    answer.slots.into_iter().map(Option::unwrap).collect()
}

pub(super) fn sources(p: &Plan) {
    let src = open("oracle", false);
    let [x, y, t] = p.new.map(|i| get(&src, i));
    let pin = get(&src, p.pin);
    src.close().unwrap();
    let (mut a, _, _) = pair("left");
    let (mut b, _, _) = pair("right");
    let (mut a2, _, _) = pair("waiting");
    receive(&mut a2, &[x.clone(), y.clone()], 2, false);
    assert_eq!(
        deliver(&mut a2, std::slice::from_ref(&pin)),
        [Response::New(State::Parked)]
    );
    a2.close().unwrap();
    receive(&mut a, &[x, y.clone()], 2, false);
    receive(&mut b, &[y, t], 2, false);
    assert_eq!(deliver(&mut a, &[pin]), [Response::New(State::Parked)]);
    assert_eq!(state_of(&a, p.new[2]), None);
    assert_eq!(state_of(&b, p.new[0]), None);
    assert_eq!(state_of(&b, p.pin), None);
    assert_eq!(get(&a, p.new[1]), get(&b, p.new[1]));
    let heads = [p.old[0], p.new[1], p.new[2]];
    let heads = b
        .test_reader()
        .at_cut(|c| c.maximal_l(&heads.into()))
        .unwrap()
        .unwrap();
    let decoy = submit(
        &mut b,
        6,
        Command::AnchorCreate {
            base: base(115, heads),
            name: "edition",
            message: "",
        },
    )
    .inline_ops[0]
        .id;
    assert_ne!(decoy, p.pin);
    p.check(&mut b, At::Anchor(decoy), 6);
    save("decoy", &[decoy.0]);
    a.close().unwrap();
    b.close().unwrap();
}

// All 13 ordered partitions of three scopes. Frame sets are equal, local receipts differ.
pub(super) fn partitions(p: &Plan) {
    let source = open("oracle", false);
    let rows = p.new.map(|i| get(&source, i));
    let seal = get(&source, p.pin);
    source.close().unwrap();
    let mut sequences = std::collections::BTreeSet::new();
    let mut flat = std::collections::BTreeMap::new();
    for first in 1_u8..=7 {
        for second in 0_u8..=7 {
            if first & second != 0 || ((first == 7) != (second == 0)) {
                continue;
            }
            let name = format!("group-{first}-{second}");
            let (mut e, _, _) = pair(&name);
            let mut got = 0;
            let mut receipts = Vec::new();
            for (k, mask) in [first, second, 7 ^ first ^ second].into_iter().enumerate() {
                if mask == 0 {
                    continue;
                }
                let indices = || (0..3).filter(|j| mask & (1 << j) != 0);
                let heads: Frontier = indices().map(|j| p.old[j]).collect();
                let r = submit(&mut e, [5, 8, 9][k], undo(base(114, heads), 101));
                assert_eq!(r.op_count, u64::from(mask.count_ones()));
                assert_eq!(r.digest == p.digest, mask == 7);
                for j in indices() {
                    assert!(r.inline_ops.iter().any(|op| op.id == p.new[j]));
                    assert_eq!(get(&e, p.new[j]), rows[j]);
                }
                receipts.push(r);
                got |= mask;
                p.check(&mut e, At::Tip, got);
            }
            assert_eq!(got, 7);
            assert_eq!(anchor(&mut e, p.new), p.pin);
            let mut e = reopen(e, &name);
            assert_eq!(get(&e, p.pin), seal);
            p.check(&mut e, At::Anchor(p.pin), 7);

            let mut series = Vec::new();
            let mut order = Vec::new();
            let mut cut = p.old;
            let mut seen = 0;
            for r in receipts {
                let RequestStatus::Receipt(saved) = e.request_status(r.key, r.digest).unwrap()
                else {
                    panic!()
                };
                assert_eq!(r, saved);
                let mut block = 0_u8;
                for slot in saved.inline_ops {
                    let j = p.new.iter().position(|&x| x == slot.id).unwrap();
                    order.push(j);
                    block |= 1 << j;
                    cut[j] = slot.id;
                }
                assert_eq!(block & seen, 0);
                seen |= block;
                series.push(block);
                p.check(&mut e, At::Frontier(cut.into()), seen);
            }
            e.close().unwrap();
            assert_eq!(seen, 7);
            assert!(sequences.insert(series));
            *flat.entry(order).or_insert(0) += 1;
        }
    }
    assert_eq!(sequences.len(), 13);
    assert_eq!(flat.len(), 6);
    assert_eq!(flat.values().copied().max(), Some(4));
}

// Only originals the comparison workers actually offer. An admitted dependency
// may also wake an original already parked at the destination.
fn send(s: &Engine, e: &mut Engine, ids: &[OpId]) {
    use transfer::{page, plan};
    let mut offers = plan(s, e, 1);
    let mut offered = Vec::new();
    for _ in ids {
        offered.extend(page(&mut offers, e, 1));
    }
    drop(offers);
    assert_eq!(
        offered.iter().map(|f| id(f)).collect::<Frontier>(),
        ids.iter().copied().collect()
    );
    assert_eq!(
        deliver(e, &offered),
        vec![Response::New(State::Admitted); ids.len()]
    );
    assert!(matches!(
        plan(s, e, 1).page().unwrap(),
        deve_model::wire::sync::Body::End { slots: 0, .. }
    ));
}

pub(super) fn plans(p: &Plan) {
    let [x, y, t] = p.new;
    let [decoy] = load("decoy");
    for (name, route) in [
        (
            "ab",
            [("left", vec![x, y], 3), ("right", vec![t, OpId(decoy)], 7)],
        ),
        (
            "ba",
            [("right", vec![t, y, OpId(decoy)], 6), ("left", vec![x], 7)],
        ),
        (
            "relay",
            [
                ("waiting", vec![x, y], 3),
                ("right", vec![t, OpId(decoy)], 7),
            ],
        ),
    ] {
        let (mut e, _, _) = pair(name);
        for (src, ids, mask) in route {
            let s = open(src, false);
            send(&s, &mut e, &ids);
            s.close().unwrap();
            e = reopen(e, name);
            observed(p, &mut e, mask);
        }
        let last = if name == "relay" {
            let mut a = open("waiting", false);
            observed(p, &mut a, 11);
            send(&e, &mut a, &[t, OpId(decoy)]);
            let mut a = reopen(a, "waiting");
            observed(p, &mut a, 15);
            a
        } else {
            open("oracle", false)
        };
        send(&last, &mut e, &[p.pin]);
        last.close().unwrap();
        let mut e = reopen(e, name);
        observed(p, &mut e, 15);
        e.close().unwrap();
    }
}

fn fetch(p: &Plan) -> [Vec<u8>; 4] {
    let a = open("left", false);
    let b = open("right", false);
    assert_eq!(state_of(&a, p.pin), Some(State::Parked));
    let rows = [
        get(&a, p.new[0]),
        get(&b, p.new[1]),
        get(&b, p.new[2]),
        get(&a, p.pin),
    ];
    a.close().unwrap();
    b.close().unwrap();
    rows
}

fn observed(p: &Plan, e: &mut Engine, mask: u8) {
    assert!(p.status(e).is_none());
    for (j, id) in p.new.iter().enumerate() {
        assert_eq!(
            state_of(e, *id),
            (mask & (1 << j) != 0).then_some(State::Admitted)
        );
    }
    let expected = match mask {
        15 => Some(State::Admitted),
        8..=14 => Some(State::Parked),
        _ => None,
    };
    let actual = state_of(e, p.pin);
    assert_eq!(actual, expected);
    // The observer chooses one read token once, then passes it to all three scopes.
    let chosen = if actual == Some(State::Admitted) {
        let Payload::Anchor(a) = read(e, p.pin).payload else {
            panic!()
        };
        assert_eq!(a.frontier, Frontier::from(p.new));
        At::Anchor(p.pin)
    } else {
        assert!(matches!(
            e.view_get(
                MAIN,
                &At::Anchor(p.pin),
                Scope::Tree,
                None,
                NonZeroUsize::MAX
            ),
            Err(ReadError::UnknownAnchor)
        ));
        At::Frontier(p.old.into())
    };
    p.check(e, chosen, if mask == 15 { 7 } else { 0 });
    p.check(e, At::Tip, mask & 7);
    p.check(e, At::Frontier(p.old.into()), 0);
}

fn finish(p: &Plan, e: &mut Engine, mut mask: u8, raw: &[Vec<u8>; 4]) {
    for j in [3, 2, 1, 0] {
        let slot = deliver(e, &raw[j..=j]);
        let seen = mask & (1 << j) != 0;
        mask |= 1 << j;
        let status = if j == 3 && mask != 15 {
            State::Parked
        } else {
            State::Admitted
        };
        assert_eq!(
            slot,
            [if seen {
                Response::Duplicate(status)
            } else {
                Response::New(status)
            }]
        );
        observed(p, e, mask);
    }
    // Even after a successful pinned read, v1 still serves six partial historical cuts.
    for m in 1..7 {
        let mut cut = p.old;
        for (i, head) in cut.iter_mut().enumerate() {
            if m & (1 << i) != 0 {
                *head = p.new[i];
            }
        }
        p.check(e, At::Frontier(cut.into()), m);
    }
}

pub(super) fn run(p: &Plan, e: &mut Engine, mode: &str, mut args: impl Iterator<Item = String>) {
    let raw = fetch(p);
    match mode {
        "subset" => {
            let mask = args.next().unwrap().parse::<u8>().unwrap();
            let batch: Vec<_> = (0..4)
                .rev()
                .filter(|j| mask & (1 << j) != 0)
                .map(|j| raw[j].clone())
                .collect();
            if !batch.is_empty() {
                deliver(e, &batch);
            }
            observed(p, e, mask);
        }
        "order" => {
            let mut mask = 0;
            for byte in args.next().unwrap().bytes() {
                let j = usize::from(byte - b'0');
                deliver(e, &raw[j..=j]);
                mask |= 1 << j;
                observed(p, e, mask);
            }
            assert_eq!(mask, 15);
        }
        "batch" | "tail" => {
            let wires = if mode == "batch" {
                vec![
                    raw[3].clone(),
                    raw[0].clone(),
                    raw[1].clone(),
                    raw[2].clone(),
                ]
            } else {
                vec![raw[2].clone()]
            };
            stopped(args.next().unwrap(), || deliver(e, &wires));
            observed(p, e, 15);
        }
        "recover" => {
            let old = args.next().unwrap().parse::<u8>().unwrap();
            let done = state_of(e, p.pin) == Some(State::Admitted);
            let mask = if done { 15 } else { old };
            observed(p, e, mask);
            println!("{}", if done { "new" } else { "old" });
            finish(p, e, mask, &raw);
        }
        "mixed" => {
            let [x, mut y, t, a] = raw.clone();
            *y.last_mut().unwrap() ^= 1;
            assert_eq!(id(&y), p.new[1]);
            let slots = deliver(e, &[a, x, y, t]);
            assert_eq!(slots[2], Response::CopyRefused(Error::BadSignature));
            observed(p, e, 13);
        }
        "decoy" => {
            let b = open("right", false);
            let [d] = load("decoy");
            let decoy = get(&b, OpId(d));
            b.close().unwrap();
            receive(e, &[raw[1].clone(), raw[2].clone(), decoy], 3, false);
            p.check(e, At::Anchor(OpId(d)), 6);
            observed(p, e, 6);
        }
        "complete" => {
            observed(p, e, 15);
            let old = At::Frontier(p.old.into());
            let new = At::Anchor(p.pin);
            // Reopen a page of the same edition after a later command.
            page(e, p.nodes[0], new.clone(), "", p.old[0]);
            submit(e, 7, redo(base(116, p.new), &p.new));
            p.check(e, At::Tip, 0);
            p.check(e, new, 7);
            p.check(e, old, 0);
        }
        _ => panic!("unknown scenario {mode}"),
    }
}
