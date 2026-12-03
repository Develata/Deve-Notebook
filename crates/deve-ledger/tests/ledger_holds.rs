//! Replica limits and holds (`docs/work/1b-b5.md` §A.7, "Replica limits",
//! "Holds within a DAG", "Raising the limits"), tested with the text
//! kernel's own capacity seam (`Ledger::set_capacity_limit`, `testkit`),
//! never a re-implemented limit.
//!
//! The seam's value is the **first illegal total**: after an op, the
//! document's totals of events, inserted characters and parent links must
//! each stay strictly below it. The histories follow the review records:
//! the r2 and r3 hold cases, the r3 three-level case, and the r8/r9
//! two-document vector.

mod common;
mod harness;
mod support;

use deve_crdt::tree::TreeReplica;
use deve_ledger::{Hold, Ledger, Rejection, State};
use deve_model::{OpId, Payload};
use harness::{forged, frame, frame_with, insert, ledger, node, second_signature, signed, text_op};
use std::collections::BTreeMap;
use support::{Signed, World};

/// Named ops: fixture rows and ops built for one scenario.
struct Ops {
    world: World,
    ops: BTreeMap<&'static str, Signed>,
}

impl Ops {
    fn new(rows: &[&'static str]) -> Self {
        let world = World::build();
        let ops = rows.iter().map(|&r| (r, world.get(r).clone())).collect();
        Self { world, ops }
    }

    fn add(&mut self, name: &'static str, s: Signed) {
        assert!(self.ops.insert(name, s).is_none(), "{name} twice");
    }

    fn id(&self, name: &str) -> OpId {
        self.ops[name].id
    }

    /// Delivers `steps` in order, checking each exact response.
    fn deliver(&self, l: &mut Ledger, steps: &[(&str, &str)]) {
        for (name, want) in steps {
            let got = l.deliver(&frame(&self.ops[name])).to_string();
            assert_eq!(&got, want, "{name}");
        }
    }

    /// The state of every named op, as `state` or `state(reason)`.
    fn states(&self, l: &Ledger) -> BTreeMap<&'static str, String> {
        self.ops
            .iter()
            .map(|(name, s)| {
                let state = match l.state(&s.id) {
                    None => "-".to_owned(),
                    Some(st @ State::Held(_)) => format!("held({})", st.reason().unwrap()),
                    Some(st) => st.to_string(),
                };
                (*name, state)
            })
            .collect()
    }
}

fn held(h: Hold) -> State {
    State::Held(h)
}

/// The r2 and r3 hold cases on one history, in three delivery orders, with
/// a first illegal total of 3. `t0` inserts "ab" (1 event, 2 characters),
/// so `tX` would make 3 characters: it gets `CapacityExceeded` and `c0`
/// holds.
///
/// - `c` depends on the held `tX` and on `s2`, a recorded rejection: the
///   rejection wins in every order, including when `c` is held first.
/// - `s2` (stage 10) and `tw` (stage 9) arriving after the hold are still
///   rejected inside the held document.
/// - `uE` and `oob` pass stages 7–10 in the held document, so they are
///   held, not `EmptyUndo` or `OutOfRange`.
/// - The tree never holds: eight tree ops pass a limit of 3.
/// - Held resends keep the first signature.
/// - After raising, the holds clear and the held ops get their own results.
fn hold_history() -> Ops {
    let mut ops = Ops::new(&[
        "g1", "g3", "r3", "c0", "t0", "tX", "s2", "uE", "tw", "m1", "m2", "m3", "m4", "m5", "tu",
        "m7",
    ]);
    let (tx, s2, t0) = (ops.id("tX"), ops.id("s2"), ops.id("t0"));
    let c = text_op(&ops.world, "c0", insert(0, "z"), &[tx], &[s2], 1001);
    let e = text_op(&ops.world, "c0", insert(0, "z"), &[tx], &[], 1002);
    let oob = text_op(&ops.world, "c0", insert(9, "z"), &[t0], &[], 1003);
    ops.add("c", c);
    ops.add("e", e);
    ops.add("oob", oob);
    ops
}

const ORDER_1: &[(&str, &str)] = &[
    ("g1", "new:admitted"),
    ("g3", "new:admitted"),
    ("r3", "new:admitted"),
    ("c0", "new:admitted"),
    ("t0", "new:admitted"),
    ("tX", "new:held"),
    ("s2", "new:Unauthorized:Revoked"),
    ("c", "new:DependsOnRejected"),
    ("e", "new:held"),
    ("uE", "new:held"),
    ("oob", "new:held"),
    ("m1", "new:admitted"),
    ("tw", "new:WrongParentDag"),
    ("m2", "new:admitted"),
    ("m3", "new:admitted"),
    ("m4", "new:admitted"),
    ("m5", "new:admitted"),
    ("tu", "new:admitted"),
    ("m7", "new:admitted"),
];

/// The r2 review's order: `c` parks, then `tX` holds (so `c` is held),
/// then `s2` is rejected (so `c` is rejected).
const ORDER_2: &[(&str, &str)] = &[
    ("c", "new:parked"),
    ("e", "new:parked"),
    ("m7", "new:parked"),
    ("tu", "new:parked"),
    ("m5", "new:parked"),
    ("m4", "new:parked"),
    ("m3", "new:parked"),
    ("m2", "new:parked"),
    ("m1", "new:parked"),
    ("g1", "new:admitted"),
    ("c0", "new:admitted"),
    ("t0", "new:admitted"),
    ("tX", "new:held"),
    ("s2", "new:parked"),
    ("r3", "new:parked"),
    ("g3", "new:admitted"),
    ("tw", "new:WrongParentDag"),
    ("uE", "new:held"),
    ("oob", "new:held"),
];

/// The rejection is known before the hold: stage 7 rejects `c` at once.
const ORDER_3: &[(&str, &str)] = &[
    ("g3", "new:admitted"),
    ("r3", "new:admitted"),
    ("g1", "new:admitted"),
    ("c0", "new:admitted"),
    ("t0", "new:admitted"),
    ("s2", "new:Unauthorized:Revoked"),
    ("c", "new:DependsOnRejected"),
    ("m1", "new:admitted"),
    ("tw", "new:WrongParentDag"),
    ("tX", "new:held"),
    ("e", "new:held"),
    ("uE", "new:held"),
    ("oob", "new:held"),
    ("m2", "new:admitted"),
    ("m3", "new:admitted"),
    ("m4", "new:admitted"),
    ("m5", "new:admitted"),
    ("tu", "new:admitted"),
    ("m7", "new:admitted"),
];

#[test]
fn held_dependency_against_recorded_rejection_in_three_orders() {
    let ops = hold_history();
    let c0 = node(&ops.world, "c0");
    let mut held_snapshots = Vec::new();
    let mut raised_snapshots = Vec::new();
    let mut stepped = false;
    for (n, order) in [ORDER_1, ORDER_2, ORDER_3].into_iter().enumerate() {
        assert_eq!(order.len(), ops.ops.len(), "every op once");
        let mut l = ledger(&[1]);
        l.set_capacity_limit(3);
        if n == 1 {
            // Step through the r2 review's transitions of `c`.
            stepped = true;
            assert_eq!(order[12].0, "tX");
            assert_eq!(order[15].0, "g3");
            ops.deliver(&mut l, &order[..12]);
            assert_eq!(l.state(&ops.id("c")), Some(State::Parked));
            ops.deliver(&mut l, &order[12..13]);
            assert_eq!(l.state(&ops.id("c")), Some(held(Hold::DependsOnHeld)));
            ops.deliver(&mut l, &order[13..16]);
            assert_eq!(
                l.state(&ops.id("c")),
                Some(State::Rejected(Rejection::DependsOnRejected))
            );
            ops.deliver(&mut l, &order[16..]);
        } else {
            ops.deliver(&mut l, order);
        }

        let want: BTreeMap<&str, String> = [
            ("c", "DependsOnRejected"),
            ("e", "held(DependsOnHeld)"),
            ("oob", "held(CapacityExceeded)"),
            ("s2", "Unauthorized:Revoked"),
            ("tX", "held(CapacityExceeded)"),
            ("tw", "WrongParentDag"),
            ("uE", "held(CapacityExceeded)"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_owned()))
        .collect();
        for (name, state) in ops.states(&l) {
            let expected = want.get(name).cloned().unwrap_or("admitted".to_owned());
            assert_eq!(state, expected, "{name}");
        }
        assert!(l.is_held(&c0), "c0 holds");
        assert_eq!(l.text(&c0).as_deref(), Some("ab"), "served up to the hold");
        // The tree never holds: eight tree ops pass a limit of 3.
        assert_eq!(l.tree().nodes().len(), 4);

        // Held resends keep the first signature. All three are signed by
        // `D1`.
        for name in ["tX", "e", "uE"] {
            let s = &ops.ops[name];
            let before = l.snapshot();
            let first = l.deliver(&frame(s)).to_string();
            let other = l
                .deliver(&frame_with(s, &second_signature("D1", &s.body)))
                .to_string();
            let bad = l.deliver(&frame_with(s, &forged(s))).to_string();
            assert_eq!(first, "duplicate:held", "{name}");
            assert_eq!(other, "duplicate:held", "{name}");
            assert_eq!(bad, "copy-refused:BadSignature", "{name}");
            assert_eq!(l.kept_signature(&s.id), Some(&s.signature), "{name}");
            assert_eq!(l.snapshot(), before, "{name}");
        }
        held_snapshots.push(l.snapshot());

        // Raise: every hold clears and every held op re-runs.
        l.set_capacity_limit(100);
        l.raise_limits();
        let raised: BTreeMap<&str, String> = [
            ("c", "DependsOnRejected"),
            ("oob", "OutOfRange"),
            ("s2", "Unauthorized:Revoked"),
            ("tw", "WrongParentDag"),
            ("uE", "EmptyUndo"),
        ]
        .into_iter()
        .map(|(k, v)| (k, v.to_owned()))
        .collect();
        for (name, state) in ops.states(&l) {
            let expected = raised.get(name).cloned().unwrap_or("admitted".to_owned());
            assert_eq!(state, expected, "{name} after the raise");
        }
        assert!(!l.is_held(&c0));
        assert_eq!(l.text(&c0).as_deref(), Some("zXab"));
        let tx = &ops.ops["tX"];
        assert_eq!(l.kept_signature(&tx.id), Some(&tx.signature));
        raised_snapshots.push(l.snapshot());
    }
    assert!(stepped, "the r2 transitions were checked");
    assert_eq!(held_snapshots.len(), 3);
    assert!(held_snapshots.windows(2).all(|w| w[0] == w[1]));
    assert!(raised_snapshots.windows(2).all(|w| w[0] == w[1]));
}

/// The r3 review's three-level case. `h` (= `tX`) holds by capacity; `p`
/// depends on `h` and on `m`, which is missing; `q` depends on `p` only.
/// All three are held. After the raise `h` is admitted, and `p` and `q`
/// are parked, because `p` still waits on `m`. Run in both arrival orders,
/// including `q, p, h`, where `q` and `p` arrive before `h`. The raise
/// puts all three in one work list; each step takes the smallest `OpId`
/// in it then, and an op woken again runs again.
#[test]
fn three_level_case() {
    let mut ops = Ops::new(&["g1", "c0", "t0", "tX"]);
    let (t0, h) = (ops.id("t0"), ops.id("tX"));
    let m = text_op(&ops.world, "c0", insert(0, "m"), &[t0], &[], 1010);
    let p = text_op(&ops.world, "c0", insert(0, "p"), &[h], &[m.id], 1011);
    let q = text_op(&ops.world, "c0", insert(0, "q"), &[p.id], &[], 1012);
    ops.add("m", m);
    ops.add("p", p);
    ops.add("q", q);
    let orders: [&[(&str, &str)]; 2] = [
        &[
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("t0", "new:admitted"),
            ("tX", "new:held"),
            ("p", "new:held"),
            ("q", "new:held"),
        ],
        &[
            ("q", "new:parked"),
            ("p", "new:parked"),
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("t0", "new:admitted"),
            ("tX", "new:held"),
        ],
    ];
    let c0 = node(&ops.world, "c0");
    for order in orders {
        let mut l = ledger(&[1]);
        l.set_capacity_limit(3);
        ops.deliver(&mut l, order);
        let s = ops.states(&l);
        assert_eq!(s["tX"], "held(CapacityExceeded)");
        assert_eq!(s["p"], "held(DependsOnHeld)", "held ranks above missing");
        assert_eq!(s["q"], "held(DependsOnHeld)");

        l.set_capacity_limit(100);
        l.raise_limits();
        assert_eq!(l.state(&ops.id("tX")), Some(State::Admitted));
        assert_eq!(l.state(&ops.id("p")), Some(State::Parked));
        assert_eq!(l.state(&ops.id("q")), Some(State::Parked), "q re-runs too");
        assert_eq!(
            l.state(&ops.id("p")).and_then(State::reason),
            Some("MissingDependency")
        );
        assert!(!l.is_held(&c0));

        ops.deliver(&mut l, &[("m", "new:admitted")]);
        assert_eq!(l.state(&ops.id("p")), Some(State::Admitted));
        assert_eq!(l.state(&ops.id("q")), Some(State::Admitted));
    }
}

/// The boundary. With no explicit limit the ledger never calls the seam,
/// so the kernel's own limit (`u32::MAX`) applies and everything below is
/// admitted. With a first illegal total of 3, two events fit and the third
/// holds; with 4, it fits.
#[test]
fn first_illegal_total() {
    let mut ops = Ops::new(&["g1", "c0"]);
    let c0 = ops.id("c0");
    // Three single-character inserts in a chain: (1,1,0), (2,2,1), (3,3,2).
    let a = text_op(&ops.world, "c0", insert(0, "a"), &[], &[c0], 1020);
    let b = text_op(&ops.world, "c0", insert(1, "b"), &[a.id], &[], 1021);
    let c = text_op(&ops.world, "c0", insert(2, "c"), &[b.id], &[], 1022);
    // The event bound alone: (1,1,0), then a delete (2,1,1), then a
    // concurrent insert (3,2,1): only the event total reaches 3.
    let d = text_op(
        &ops.world,
        "c0",
        Payload::Delete { pos: 0, len: 1 },
        &[a.id],
        &[],
        1023,
    );
    let z = text_op(&ops.world, "c0", insert(0, "z"), &[], &[c0], 1024);
    ops.add("a", a);
    ops.add("b", b);
    ops.add("c", c);
    ops.add("d", d);
    ops.add("z", z);
    let base = [("g1", "new:admitted"), ("c0", "new:admitted")];
    let chain = [
        ("a", "new:admitted"),
        ("b", "new:admitted"),
        ("c", "new:held"),
    ];
    let events = [
        ("a", "new:admitted"),
        ("d", "new:admitted"),
        ("z", "new:held"),
    ];
    let doc = node(&ops.world, "c0");

    for steps in [&chain, &events] {
        let mut l = ledger(&[1]);
        l.set_capacity_limit(3);
        ops.deliver(&mut l, &base);
        ops.deliver(&mut l, steps);
        assert!(l.is_held(&doc));
        assert_eq!(
            l.state(&ops.id(steps[2].0)).and_then(State::reason),
            Some("CapacityExceeded")
        );
    }

    let mut l = ledger(&[1]);
    l.set_capacity_limit(4);
    ops.deliver(&mut l, &base);
    ops.deliver(&mut l, &[chain[0], chain[1], ("c", "new:admitted")]);
    assert_eq!(l.text(&doc).as_deref(), Some("abc"));

    let mut l = ledger(&[1]);
    ops.deliver(&mut l, &base);
    ops.deliver(&mut l, &[chain[0], chain[1], ("c", "new:admitted")]);
    ops.deliver(&mut l, &[("d", "new:admitted"), ("z", "new:admitted")]);
    assert!(!l.is_held(&doc));
}

/// The r8/r9 two-document vector, with a first illegal total of 3. In X
/// (`c0`), `t0` inserts "ab" and `x` inserts a third character: X holds. In
/// Y (`m1`), `y` names `x` in `auth_deps` and is `DependsOnHeld`; an
/// independent `z` is admitted and Y does not hold. A `y2` that also
/// depends on a recorded rejection is `DependsOnRejected`; an op of the
/// held X with only a missing dependency is parked.
#[test]
fn hold_never_spreads_to_another_document() {
    let mut ops = Ops::new(&["g1", "g3", "r3", "c0", "m1", "t0", "s2"]);
    let (t0, m1, s2) = (ops.id("t0"), ops.id("m1"), ops.id("s2"));
    let x = text_op(&ops.world, "c0", insert(2, "c"), &[t0], &[], 1030);
    let y = text_op(&ops.world, "m1", insert(0, "y"), &[], &[m1, x.id], 1031);
    let z = text_op(&ops.world, "m1", insert(0, "z"), &[], &[m1], 1032);
    let y2 = text_op(&ops.world, "m1", insert(0, "y"), &[], &[m1, x.id, s2], 1033);
    let absent = text_op(&ops.world, "c0", insert(0, "?"), &[t0], &[], 1034);
    let w = text_op(&ops.world, "c0", insert(0, "w"), &[t0], &[absent.id], 1035);
    ops.add("x", x);
    ops.add("y", y);
    ops.add("z", z);
    ops.add("y2", y2);
    ops.add("w", w);
    let (doc_x, doc_y) = (node(&ops.world, "c0"), node(&ops.world, "m1"));

    let orders: [&[(&str, &str)]; 2] = [
        &[
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("m1", "new:admitted"),
            ("t0", "new:admitted"),
            ("x", "new:held"),
            ("y", "new:held"),
            ("z", "new:admitted"),
            ("g3", "new:admitted"),
            ("r3", "new:admitted"),
            ("s2", "new:Unauthorized:Revoked"),
            ("y2", "new:DependsOnRejected"),
            ("w", "new:parked"),
        ],
        // `y` first: parked, then held when `x` holds.
        &[
            ("y", "new:parked"),
            ("y2", "new:parked"),
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("m1", "new:admitted"),
            ("t0", "new:admitted"),
            ("x", "new:held"),
            ("w", "new:parked"),
            ("z", "new:admitted"),
            ("g3", "new:admitted"),
            ("r3", "new:admitted"),
            ("s2", "new:Unauthorized:Revoked"),
        ],
    ];
    for order in orders {
        let mut l = ledger(&[1]);
        l.set_capacity_limit(3);
        ops.deliver(&mut l, order);
        let s = ops.states(&l);
        assert_eq!(s["x"], "held(CapacityExceeded)");
        assert_eq!(s["y"], "held(DependsOnHeld)");
        assert_eq!(s["z"], "admitted");
        assert_eq!(s["y2"], "DependsOnRejected");
        assert_eq!(s["w"], "parked");
        assert!(l.is_held(&doc_x));
        assert!(!l.is_held(&doc_y), "only stage 12 holds a document");
        assert_eq!(l.text(&doc_y).as_deref(), Some("z"));

        l.set_capacity_limit(100);
        l.raise_limits();
        assert_eq!(l.state(&ops.id("x")), Some(State::Admitted));
        assert_eq!(l.state(&ops.id("y")), Some(State::Admitted));
        assert_eq!(l.state(&ops.id("w")), Some(State::Parked));
        assert_eq!(l.text(&doc_x).as_deref(), Some("abc"));
    }
}

/// A raise with a limit that is still too small re-holds what does not
/// fit, and the production entry point with the kernel's limit keeps every
/// admitted op as it was.
#[test]
fn raise_without_room_holds_again() {
    let ops = Ops::new(&["g1", "c0", "t0", "tX"]);
    let mut l = ledger(&[1]);
    l.set_capacity_limit(3);
    ops.deliver(
        &mut l,
        &[
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("t0", "new:admitted"),
            ("tX", "new:held"),
        ],
    );
    let before = l.snapshot();
    l.raise_limits();
    assert_eq!(l.snapshot(), before);
    let doc = node(&ops.world, "c0");
    assert!(l.is_held(&doc));
    l.set_capacity_limit(4);
    l.raise_limits();
    assert_eq!(l.state(&ops.id("tX")), Some(State::Admitted));
    assert!(!l.is_held(&doc));
}

/// Two ops woken together compete for the last room in one document
/// (`docs/work/2-s1.md` §6; joint review, finding C3). With a first illegal
/// total of 3, `d` inserts "a" (1, 1, 0), and either `x` or `y`, both on
/// `{d}`, fits (2, 2, 1), but not both. Both arrive before `d`, park, and
/// are woken by `d` in one fixpoint. The fixpoint runs its work list in
/// `OpId` order, so the smaller `OpId` takes the room whichever arrived
/// first: the settled states do not depend on the order of these two
/// arrivals. An op that arrived after `d` would be judged at delivery and
/// could take the room itself; this test is only about ops woken together.
#[test]
fn ops_woken_together_take_the_room_in_op_id_order() {
    let mut ops = Ops::new(&["g1", "c0"]);
    let c0 = ops.id("c0");
    let d = text_op(&ops.world, "c0", insert(0, "a"), &[], &[c0], 1030);
    let x = text_op(&ops.world, "c0", insert(1, "b"), &[d.id], &[], 1031);
    let y = text_op(&ops.world, "c0", insert(1, "c"), &[d.id], &[], 1032);
    ops.add("d", d);
    ops.add("x", x);
    ops.add("y", y);
    let (first, second) = if ops.id("x") < ops.id("y") {
        ("x", "y")
    } else {
        ("y", "x")
    };

    let mut settled = Vec::new();
    for arrival in [["x", "y"], ["y", "x"]] {
        let mut l = ledger(&[1]);
        l.set_capacity_limit(3);
        ops.deliver(
            &mut l,
            &[
                ("g1", "new:admitted"),
                ("c0", "new:admitted"),
                (arrival[0], "new:parked"),
                (arrival[1], "new:parked"),
                ("d", "new:admitted"),
            ],
        );
        let states = ops.states(&l);
        assert_eq!(states[first], "admitted", "arrival {arrival:?}");
        assert_eq!(
            states[second], "held(CapacityExceeded)",
            "arrival {arrival:?}"
        );
        assert!(l.is_held(&node(&ops.world, "c0")));
        settled.push(states);
    }
    assert_eq!(settled[0], settled[1]);
}

/// A raise runs one dynamic work list, not the held ops first and their
/// wake-ups after (C3 code review). `p` and `r` each insert one character
/// on `{d}`, and `q` one on `{p}`, with `q < p < r` by `OpId` (intents are
/// searched for that order; nothing else depends on them). Under a first
/// illegal total of 2, all three are held. Raised to 4, there is room for
/// two: the list runs `q` (still `DependsOnHeld`), then `p`, which wakes
/// `q` back into the list ahead of `r`. So `p` and `q` are admitted and `r`
/// holds; scanning the held ops before the wake-ups would admit `p` and `r`.
/// They arrive `p, r, q`, so arrival order would also admit `p` and `r`.
#[test]
fn raise_runs_one_work_list_in_op_id_order() {
    let mut ops = Ops::new(&["g1", "c0"]);
    let c0 = ops.id("c0");
    let d = text_op(&ops.world, "c0", insert(0, "a"), &[], &[c0], 1040);
    let p = text_op(&ops.world, "c0", insert(1, "b"), &[d.id], &[], 1041);
    let q = (1042..)
        .map(|i| text_op(&ops.world, "c0", insert(2, "c"), &[p.id], &[], i))
        .find(|q| q.id < p.id)
        .expect("some intent gives q < p");
    let r = (2042..)
        .map(|i| text_op(&ops.world, "c0", insert(1, "z"), &[d.id], &[], i))
        .find(|r| r.id > p.id)
        .expect("some intent gives r > p");
    ops.add("d", d);
    ops.add("p", p);
    ops.add("q", q);
    ops.add("r", r);

    let mut l = ledger(&[1]);
    l.set_capacity_limit(2);
    ops.deliver(
        &mut l,
        &[
            ("g1", "new:admitted"),
            ("c0", "new:admitted"),
            ("d", "new:admitted"),
            ("p", "new:held"),
            ("r", "new:held"),
            ("q", "new:held"),
        ],
    );
    l.set_capacity_limit(4);
    l.raise_limits();
    let states = ops.states(&l);
    assert_eq!(states["p"], "admitted");
    assert_eq!(states["q"], "admitted");
    assert_eq!(states["r"], "held(CapacityExceeded)");
    assert_eq!(l.text(&node(&ops.world, "c0")).as_deref(), Some("abc"));
}

/// A grant is a governance op with no kernel: `signed` builds one by hand
/// so the helper is exercised, and it is admitted under any limit.
#[test]
fn governance_ops_never_hold() {
    let world = World::build();
    let mut grant = world.get("g8").op.clone();
    grant.auth_deps = deve_model::Frontier::root();
    let g = signed(grant, "R");
    let mut l = ledger(&[1]);
    l.set_capacity_limit(1);
    assert_eq!(l.deliver(&frame(&g)).to_string(), "new:admitted");
}
