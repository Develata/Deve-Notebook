//! Interleavings of atomic records. Fold a verified common baseline
//! between attempts. The raw semantic witnesses live in tests/promise*.
pub use crate::manual::rounds::{Counts, Route};
use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Omit {
    Nothing,
    Settlement,
    Wait,
    Relay,
    Transfer,
    LocalUndo,
    Replay,
    Crossing,
    Shrink,
    Retirement,
    Verification,
    Switch,
    Tail,
    // A liveness mutant. Once reports arrive, a participant can go away.
    RequireAnotherVote,
}

// Each bit denotes a closed contribution on top of a -> b. X forks
// after a, U undoes b. Neither can stay visible with a start at b.
const RELAY: u8 = 8;
const X: u8 = 16;
const U: u8 = 32;
const BOTH: u8 = X | U;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
enum Step {
    #[default]
    Open,
    Promised,
    Sent,
    Staged,
    Checked,
    Current,
    Done,
}
use Step::*;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Hash)]
struct State {
    round: u8,
    step: [Step; 3],
    ack: bool,
    arrived: u8,
    shown: u8,
    frozen: u8,
    received: u8,
    decision: Option<u8>,
    smaller: bool,
    typed: bool,
    linked: bool,
    retired: bool,
    away: bool,
}

#[derive(Clone, Copy)]
struct Run {
    n: usize,
    route: Route,
    omit: Omit,
}

impl Run {
    fn reports(self, s: State) -> u8 {
        let mut union = 0;
        for i in 0..self.n {
            if matches!(s.step[i], Open | Promised) {
                continue;
            }
            if i == 0 {
                union |= s.frozen;
                if self.omit != Omit::Relay {
                    union |= RELAY;
                }
            }
            match self.route {
                Route::Star if i == 0 => union |= (1 << self.n) - 1,
                Route::Peers => union |= 1 << i,
                _ => (), // client confirms, the hub holds the bytes
            }
        }
        union
    }

    fn ready(self, s: State) -> bool {
        s.step[..self.n].iter().all(|&p| p == Sent) && s.received == self.reports(s)
    }

    fn successors(self, s: State, mut push: impl FnMut(State)) {
        use Omit::*;
        let steps = &s.step[..self.n];
        if s.retired || steps.iter().all(|&p| p == Done) {
            // A retirement releases the old promises. Preserve originals
            // and retry waiting inputs before factoring out the baseline.
            push(State {
                round: s.round + 1,
                ..State::default()
            });
            return;
        }
        if !s.ack {
            push(State { ack: true, ..s });
        }
        // After the last signer hands over its answer and payload it
        // can disconnect. A committed decision can wait for it to return.
        if self.n > 1 && !s.away && self.ready(s) && s.decision.is_none() {
            push(State { away: true, ..s });
        }
        if s.away && s.decision.is_some() {
            push(State { away: false, ..s });
        }
        if s.round == 0 && (s.decision.is_none() || self.omit == Retirement) {
            // A timeout after unseen issue must not release the promise.
            push(State { retired: true, ..s });
        }
        if s.decision.is_none() {
            let reports = self.reports(s);
            if reports != s.received {
                push(State {
                    received: reports,
                    ..s
                });
            }
            if (steps.iter().all(|&p| p == Sent) || self.omit == Wait)
                && (s.received == reports || self.omit == Transfer)
                && (self.omit != RequireAnotherVote || !s.away)
            {
                push(State {
                    decision: Some(reports),
                    smaller: reports & BOTH != 0 && self.omit != Shrink,
                    ..s
                });
            }
        }
        // Zero is the receiving host. X comes from an excluded device.
        // U comes from the last signer after its own durable promise.
        // Before our promise both can enter our report. Afterwards
        // neither an ordinary signature nor the relay is cover in W.
        for (input, bypass) in [(X, Replay), (U, Crossing)] {
            if s.arrived & input != 0 || (input == U && (self.n == 1 || steps[self.n - 1] == Open))
            {
                continue;
            }
            let show = steps[0] == Open || self.omit == bypass;
            push(State {
                arrived: s.arrived | input,
                shown: if show { s.shown | input } else { s.shown },
                ..s
            });
        }
        if steps[0] != Open {
            if !s.typed {
                push(State {
                    typed: true,
                    linked: matches!(steps[0], Current | Done),
                    ..s
                });
            }
            if self.omit == LocalUndo && s.decision.is_none() {
                push(State {
                    shown: s.shown | U,
                    ..s
                });
            }
        }
        for (i, &p) in steps.iter().enumerate() {
            let mut t = s;
            t.step[i] = match p {
                Open if i + 1 < self.n || s.ack || self.omit == Settlement => {
                    if i == 0 {
                        t.frozen = s.shown;
                    }
                    Promised
                }
                Promised => Sent,
                Sent if s.decision.is_some() && (i + 1 < self.n || !s.away) => Staged,
                Staged if self.omit == Verification => Current,
                Staged => Checked,
                Checked if self.omit == Switch => Done,
                Checked => {
                    if i == 0 && self.omit != Tail {
                        t.linked = t.typed;
                    }
                    Current
                }
                Current => Done,
                _ => continue,
            };
            push(t);
        }
    }

    // Reconstruct publication rights from durable facts only. Quarantined
    // inputs stay in arrived. No permission depends on volatile messages.
    fn boot(self, s: State) -> bool {
        if s.step[self.n - 1] != Open && !s.ack {
            return false;
        }
        if s.step[0] != Open && s.shown & !s.frozen != 0 {
            return false;
        }
        if let Some(w) = s.decision {
            let required = ((1 << self.n) - 1) | RELAY | s.shown;
            if s.retired
                || w != required
                || w != s.received
                || s.smaller != (s.shown != 0)
                || s.step[..self.n]
                    .iter()
                    .any(|p| matches!(p, Open | Promised))
            {
                return false;
            }
        }
        !matches!(s.step[0], Current | Done) || s.linked == s.typed
    }

    fn legal(self, s: State, t: State) -> bool {
        if t.round != s.round {
            return s.retired || s.step[..self.n].iter().all(|&p| p == Done);
        }
        (0..self.n).all(|i| match (s.step[i], t.step[i]) {
            (p, Current) => matches!(p, Checked | Current),
            (p, Done) => matches!(p, Current | Done),
            _ => true,
        })
    }
}

/// None means a broken invariant or lost one-exchange progress. Resource
/// exhaustion panics separately, including in the omission products.
pub fn explore(n: usize, route: Route, omit: Omit) -> Option<Counts> {
    assert!((1..=3).contains(&n));
    let run = Run { n, route, omit };
    let mut counts = Counts::default();
    let mut seen = HashSet::from([State::default()]);
    let mut stack = vec![State::default()];
    while let Some(s) = stack.pop() {
        counts.states += 1;
        counts.restarts += 1;
        if !run.boot(s) {
            return None;
        }
        if s.round == 2 {
            counts.completed += 1;
            continue;
        }
        let mut ok = true;
        let mut issue = false;
        let mut type_now = false;
        let before = counts.steps;
        run.successors(s, |t| {
            counts.steps += 1;
            assert!(counts.steps <= 3_000_000);
            ok &= run.legal(s, t) && run.boot(t);
            issue |= t.decision.is_some();
            type_now |= t.typed;
            if seen.insert(t) {
                assert!(seen.len() <= 300_000);
                stack.push(t);
            }
        });
        if !ok || (run.ready(s) && !s.retired && !issue) {
            return None;
        }
        if !s.retired && matches!(s.step[0], Promised | Sent | Staged | Checked) {
            assert!(type_now);
        }
        assert_ne!(before, counts.steps, "quiet dead end: {s:?}");
    }
    assert_eq!(counts.completed, 1);
    Some(counts)
}
