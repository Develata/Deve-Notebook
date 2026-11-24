//! The 75 frozen fixture rows (`tests/common/fixtures.rs`) through the
//! whole pipeline of `docs/work/1b-b5.md` §A.7, in the table order, the
//! reverse order and fixed-seed random orders, with forged copies first and
//! resends at later positions carrying the first, a second valid, or a bad
//! signature.
//!
//! After **every** delivery the test checks the exact response, that a
//! refused or duplicate copy changed nothing, and every row's state against
//! the table-derived [`prefix_state`]. At the end every row has exactly its
//! expected outcome and `recorded` flag, every stored row keeps its first
//! signature, and the final snapshot is the same in every order. Nothing is
//! held: the replica limits are the kernel's defaults.

mod common;
mod harness;
mod support;

use common::fixtures::{FIXTURES, Fixture};
use deve_ledger::{Ledger, Snapshot};
use harness::{
    Rng, forged, frame, frame_with, ledger, position, prefix_state, second, unrecorded_response,
};
use std::collections::HashSet;
use support::World;

/// One delivered copy of a row.
#[derive(Clone, Copy, Debug)]
enum Copy {
    /// A bad signature, before the genuine copy.
    Forged,
    /// The row's own signature, first valid copy.
    Genuine,
    /// After the genuine copy: its own signature.
    First,
    /// After the genuine copy: a second valid signature.
    Second,
    /// After the genuine copy: a bad signature.
    Bad,
}

struct Run<'w> {
    world: &'w World,
    ledger: Ledger,
    delivered: HashSet<&'static str>,
    responses: usize,
}

impl<'w> Run<'w> {
    fn new(world: &'w World) -> Self {
        Self {
            world,
            ledger: ledger(&[1]),
            delivered: HashSet::new(),
            responses: 0,
        }
    }

    /// Delivers one copy and checks its response and its effect.
    fn deliver(&mut self, f: &'static Fixture, copy: Copy) {
        let s = self.world.get(f.id);
        let bytes = match copy {
            Copy::Genuine | Copy::First => frame(s),
            Copy::Second => frame_with(s, &second(self.world, f.id)),
            Copy::Forged | Copy::Bad => frame_with(s, &forged(s)),
        };
        if matches!(copy, Copy::Genuine) {
            self.delivered.insert(f.id);
        }
        let want = if !f.recorded {
            unrecorded_response(f)
        } else {
            match copy {
                Copy::Forged | Copy::Bad => "copy-refused:BadSignature".to_owned(),
                Copy::Genuine => format!("new:{}", self.expected(f.id)),
                Copy::First | Copy::Second => format!("duplicate:{}", self.expected(f.id)),
            }
        };
        let before = self.ledger.snapshot();
        let got = self.ledger.deliver(&bytes).to_string();
        assert_eq!(got, want, "{} ({copy:?})", f.id);
        self.responses += 1;
        if !(f.recorded && matches!(copy, Copy::Genuine)) {
            assert_eq!(
                self.ledger.snapshot(),
                before,
                "{} ({copy:?}) changed nothing",
                f.id
            );
        }
        self.check_states(f.id, copy);
    }

    fn expected(&self, id: &str) -> String {
        prefix_state(id, &self.delivered).expect("a delivered recorded row is stored")
    }

    /// Every row's current state equals the table-derived prefix state.
    fn check_states(&self, after: &str, copy: Copy) {
        for f in FIXTURES {
            let id = self.world.id(f.id);
            let got = self.ledger.state(&id).map(|s| s.to_string());
            assert_eq!(
                got,
                prefix_state(f.id, &self.delivered),
                "{} after {after} ({copy:?})",
                f.id
            );
        }
    }

    /// The final checks: every row's outcome, `recorded` flag and kept
    /// signature; then a late resend of every row in each signature variant.
    fn finish(mut self) -> (Snapshot, usize) {
        for f in FIXTURES {
            let s = self.world.get(f.id);
            match self.ledger.state(&s.id) {
                Some(state) => {
                    assert!(f.recorded, "{} is not recorded", f.id);
                    assert_eq!(state.to_string(), f.expected, "{}", f.id);
                    assert_eq!(
                        self.ledger.kept_signature(&s.id),
                        Some(&s.signature),
                        "{} keeps its first signature",
                        f.id
                    );
                    assert_eq!(self.ledger.kept_body(&s.id), Some(s.body.as_slice()));
                }
                None => assert!(!f.recorded, "{} is recorded", f.id),
            }
        }
        let snapshot = self.ledger.snapshot();
        for f in FIXTURES {
            for copy in [Copy::First, Copy::Second, Copy::Bad] {
                self.deliver(f, copy);
            }
        }
        assert_eq!(self.ledger.snapshot(), snapshot);
        (snapshot, self.responses)
    }
}

/// Delivers `stream` on a fresh ledger and returns the final snapshot.
fn run(world: &World, stream: &[(usize, Copy)]) -> (Snapshot, usize) {
    let mut r = Run::new(world);
    for &(i, copy) in stream {
        r.deliver(&FIXTURES[i], copy);
    }
    r.finish()
}

fn genuine(order: impl IntoIterator<Item = usize>) -> Vec<(usize, Copy)> {
    order.into_iter().map(|i| (i, Copy::Genuine)).collect()
}

/// The preconditions the order tests rely on: every dependency of a row
/// comes earlier in the table, and the prefix rule reproduces the table on
/// the full set (so the frozen outcomes are consistent with stage 7).
#[test]
fn table_is_topological_and_consistent() {
    for (i, f) in FIXTURES.iter().enumerate() {
        for d in f.parents.iter().chain(f.auth_deps.iter()) {
            assert!(position(d) < i, "{} depends on later {d}", f.id);
        }
    }
    let all: HashSet<&str> = FIXTURES.iter().map(|f| f.id).collect();
    for f in FIXTURES {
        let want = f.recorded.then(|| f.expected.to_owned());
        assert_eq!(prefix_state(f.id, &all), want, "{}", f.id);
    }
    assert_eq!(FIXTURES.len(), 76);
    assert_eq!(FIXTURES.iter().filter(|f| f.recorded).count(), 68);
}

/// In table order every dependency has already arrived, so each recorded
/// row is answered `new:<expected>` at once.
#[test]
fn table_order() {
    let world = World::build();
    let mut l = ledger(&[1]);
    for f in FIXTURES {
        let got = l.deliver(&frame(world.get(f.id))).to_string();
        let want = if f.recorded {
            format!("new:{}", f.expected)
        } else {
            unrecorded_response(f)
        };
        assert_eq!(got, want, "{}", f.id);
    }
    let (snapshot, _) = run(&world, &genuine(0..FIXTURES.len()));
    assert_eq!(l.snapshot(), snapshot);
}

/// In reverse order no dependency has arrived when a row does, so a row
/// with dependencies is answered `new:parked` and one without
/// `new:<expected>`.
#[test]
fn reverse_order() {
    let world = World::build();
    let mut l = ledger(&[1]);
    for f in FIXTURES.iter().rev() {
        let got = l.deliver(&frame(world.get(f.id))).to_string();
        let want = if !f.recorded {
            unrecorded_response(f)
        } else if f.parents.is_empty() && f.auth_deps.is_empty() {
            format!("new:{}", f.expected)
        } else {
            "new:parked".to_owned()
        };
        assert_eq!(got, want, "{}", f.id);
    }
    let (table, _) = run(&world, &genuine(0..FIXTURES.len()));
    let (reverse, _) = run(&world, &genuine((0..FIXTURES.len()).rev()));
    assert_eq!(l.snapshot(), table);
    assert_eq!(reverse, table);
}

/// A random order with copies: a forged copy before the genuine one for
/// about a third of the rows, and a resend at a random later position for
/// about half, with the first, a second valid, or a bad signature.
fn random_stream(seed: u64) -> Vec<(usize, Copy)> {
    let mut rng = Rng::new(seed);
    let mut order: Vec<usize> = (0..FIXTURES.len()).collect();
    rng.shuffle(&mut order);
    let mut stream = genuine(order);
    for i in 0..FIXTURES.len() {
        let at = |s: &[(usize, Copy)]| {
            s.iter()
                .position(|&(j, c)| j == i && matches!(c, Copy::Genuine))
                .expect("one genuine copy per row")
        };
        if rng.below(3) == 0 {
            let p = rng.below(at(&stream) + 1);
            stream.insert(p, (i, Copy::Forged));
        }
        if rng.below(2) == 0 {
            let g = at(&stream);
            let p = g + 1 + rng.below(stream.len() - g);
            let copy = [Copy::First, Copy::Second, Copy::Bad][rng.below(3)];
            stream.insert(p, (i, copy));
        }
    }
    stream
}

#[test]
fn random_orders() {
    const ORDERS: u64 = 64;
    let world = World::build();
    let (table, _) = run(&world, &genuine(0..FIXTURES.len()));
    let mut responses = 0;
    for seed in 0..ORDERS {
        let stream = random_stream(0x0b5_1300 + seed);
        let (snapshot, n) = run(&world, &stream);
        assert_eq!(snapshot, table, "seed {seed}");
        responses += n;
    }
    // Every order delivers 75 genuine copies and 225 final resends, plus
    // its own forged and late copies.
    assert!(responses > ORDERS as usize * 300);
}
