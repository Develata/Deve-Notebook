//! Exhaust a small durable protocol separately from semantic replay.
//! Each bit stands for one checked, closed payload. Device zero also
//! speaks for a third party. The last device lost a whole-request ACK.
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    Star,
    Peers,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Omit {
    Nothing,
    Notice,
    Wait,
    ThirdParty,
    Transfer,
    Settlement,
    Verify,
    Switch,
    Tail,
}

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
enum Step {
    #[default]
    Open,
    Fenced,
    Reported,
    Loaded,
    Written,
    Checked,
    Current,
    Trimmed,
    Done,
}
use Step::*;

#[derive(Clone, Copy, Debug, Default, Hash, PartialEq, Eq)]
struct Round {
    number: u8,
    step: [Step; 3],
    ack: bool,
    extra: bool,
    reports: u8,
    received: u8,
    decision: Option<u8>,
    append: bool,
    linked: bool,
}

#[derive(Debug, Default)]
pub struct Counts {
    pub states: usize,
    pub steps: usize,
    pub restarts: usize,
    pub completed: usize,
}

#[derive(Clone, Copy)]
struct Run {
    n: usize,
    route: Route,
    omit: Omit,
}

impl Run {
    // Slot 3 is an already displayed edit of a now excluded author.
    // Slot 4 can arrive during prepare. In the star the service holds
    // all ACKed work, and supplies its inventory for every client.
    fn held(self, s: Round, i: usize) -> u8 {
        if i != 0 {
            return 1 << i;
        }
        let local = match self.route {
            Route::Star => (1 << self.n) - 1,
            Route::Peers => 1,
        };
        local | 8 | if s.extra { 16 } else { 0 }
    }

    fn successors(self, s: Round, mut push: impl FnMut(Round)) {
        use Omit::*;
        let steps = &s.step[..self.n];
        if steps.iter().all(|&p| p == Done) {
            // Fold the checked decision and linked tail into the common
            // immutable prefix. Only the next delta has variable bits.
            push(Round {
                number: s.number + 1,
                ..Round::default()
            });
            return;
        }
        if !s.ack {
            push(Round { ack: true, ..s });
        }
        if !s.extra && (steps[0] == Open || self.omit == Notice) {
            push(Round { extra: true, ..s });
        }
        if s.reports != s.received {
            push(Round {
                received: s.reports,
                ..s
            });
        }
        let closed = steps.iter().all(|&p| p == Reported);
        if s.decision.is_none()
            && (closed || self.omit == Wait)
            && (s.received == s.reports || self.omit == Transfer)
        {
            push(Round {
                decision: Some(s.reports),
                ..s
            });
        }
        // One post-decision append, from the first installed device
        // to the second. The second can still be staging its replacement.
        if !s.append && matches!(steps[0], Current | Trimmed | Done) {
            push(Round {
                append: true,
                linked: matches!(steps[1], Current | Trimmed | Done),
                ..s
            });
        }
        for (i, &p) in steps.iter().enumerate() {
            let mut t = s;
            t.step[i] = match p {
                Open if i + 1 < self.n || s.ack || self.omit == Settlement => Fenced,
                Fenced => {
                    let report = if self.omit == ThirdParty {
                        1 << i
                    } else if self.route == Route::Star && i != 0 {
                        0 // signed fence only, bytes already at the service
                    } else {
                        self.held(s, i)
                    };
                    t.reports |= report;
                    Reported
                }
                Reported if s.decision.is_some() => Loaded,
                Loaded => Written,
                Written if self.omit == Verify => Current,
                Written => Checked,
                Checked if self.omit == Switch => Trimmed,
                Checked => {
                    if i == 1 && self.omit != Tail {
                        t.linked = s.append;
                    }
                    Current
                }
                Current => Trimmed,
                Trimmed => Done,
                _ => continue,
            };
            push(t);
        }
    }

    // Check publication against the actual accepted sets, independently
    // of what was reported. A crash retains just this durable record.
    fn safe(self, s: Round, t: Round) -> bool {
        if t.number != s.number {
            return s.step[..self.n].iter().all(|&p| p == Done);
        }
        if t.step[self.n - 1] != Open && !t.ack {
            return false;
        }
        if let Some(w) = t.decision {
            for i in 0..self.n {
                if matches!(t.step[i], Open | Fenced) || self.held(t, i) & !w != 0 {
                    return false;
                }
            }
            if w != t.received {
                return false;
            }
        }
        for i in 0..self.n {
            if s.step[i] != t.step[i] {
                match t.step[i] {
                    Current if s.step[i] != Checked => return false,
                    Trimmed if s.step[i] != Current => return false,
                    _ => (),
                }
            }
        }
        !matches!(t.step[1], Current | Trimmed | Done) || t.append == t.linked
    }
}

/// None is a violated invariant. A budget breach is a test failure even
/// for an omission probe. Deduplicate only complete durable records.
pub fn explore(n: usize, route: Route, omit: Omit) -> Option<Counts> {
    assert!((2..=3).contains(&n));
    let run = Run { n, route, omit };
    let mut count = Counts::default();
    let mut seen = HashSet::from([Round::default()]);
    let mut stack = vec![Round::default()];
    while let Some(s) = stack.pop() {
        count.states += 1;
        let recovered = s;
        assert!(run.safe(s, recovered));
        count.restarts += 1;
        if s.number == 2 {
            count.completed += 1;
            continue;
        }
        let before = count.steps;
        let mut ok = true;
        run.successors(recovered, |t| {
            count.steps += 1;
            assert!(count.steps <= 2_000_000);
            ok &= run.safe(s, t);
            if seen.insert(t) {
                assert!(seen.len() <= 200_000);
                stack.push(t);
            }
        });
        if !ok {
            return None;
        }
        assert_ne!(count.steps, before, "quiet dead end: {s:?}");
    }
    assert_eq!(count.completed, 1);
    Some(count)
}
