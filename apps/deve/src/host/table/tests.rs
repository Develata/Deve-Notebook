use super::*;
use std::collections::HashSet;

const GRACE: Duration = Duration::from_secs(2);
const WAIT: Duration = Duration::from_secs(3);

#[derive(Default, Clone, Copy, Debug, PartialEq, Eq)]
enum Store {
    #[default]
    Gone,
    Starting,
    Live(usize),
    Ending,
    Folder,
}

type Machine = Table<usize, usize>;

// An external observer tracks only outstanding tickets and the real stores
// (including those whose close has been ordered but hasn't returned).
#[derive(Clone, Default)]
struct Model {
    stores: [Store; 3],
    tickets: Vec<(usize, usize, Instant)>,
    /// Since when all leases of a store belong to peers at its tip.
    quiet: [Option<u64>; 3],
    asked: [bool; 3],
}

impl Model {
    /// The first in line whose store is not there.
    fn head(&self) -> Option<usize> {
        let mut keys = self.tickets.iter().map(|t| t.0);
        keys.find(|k| self.stores[*k] == Store::Gone)
    }
    fn lease(&mut self, k: usize) {
        let Store::Live(n) = &mut self.stores[k] else {
            panic!("not ready")
        };
        *n += 1;
        (self.quiet[k], self.asked[k]) = (None, false);
    }
    fn returned(&mut self, k: usize) {
        let Store::Live(n) = &mut self.stores[k] else {
            panic!("not live")
        };
        *n -= 1;
        if *n == 0 {
            (self.quiet[k], self.asked[k]) = (None, false);
        }
    }

    /// `wake`: a store that is to close still finds a peer to wake.
    fn check(&mut self, m: &mut Machine, now: Instant, wake: bool) {
        use Order::*;
        use Store::*;
        loop {
            let quiet = self.quiet;
            let at_tip = |k: &usize, n: usize| {
                assert_eq!(self.stores[*k], Live(n));
                quiet[*k]
            };
            let Some(order) = m.next(now, at_tip) else {
                break;
            };
            match order {
                Open(k) => {
                    assert_eq!(self.stores[k], Gone, "predecessor");
                    assert_eq!(Some(k), self.head(), "newcomer passed the line");
                    self.stores[k] = Starting;
                }
                Close(k) => {
                    assert_eq!(self.stores[k], Live(0), "closed with a lease");
                    if wake {
                        m.acquire(&k);
                        self.lease(k);
                    } else {
                        m.closing(&k);
                        self.stores[k] = Ending;
                    }
                }
                Park(k) => {
                    assert!(self.head().is_some(), "nobody needs the place");
                    let spare = |s: &Store| matches!(s, Ending | Live(0));
                    assert!(!self.stores.iter().any(spare), "a place is coming");
                    assert!(!self.asked.contains(&true), "one is enough");
                    assert_eq!(self.quiet[k], self.quiet.into_iter().flatten().min());
                    self.asked[k] = true;
                }
                Attach(k, id) => {
                    self.lease(k);
                    let first = self.tickets.iter().position(|t| t.0 == k).unwrap();
                    assert_eq!(self.tickets.remove(first).1, id);
                }
                Busy(id) | Stuck(id) => {
                    let pos = self.tickets.iter().position(|t| t.1 == id).unwrap();
                    let (k, _, deadline) = self.tickets.remove(pos);
                    assert!(
                        matches!(order, Stuck(_)) && self.stores[k] == Folder
                            || matches!(order, Busy(_)) && deadline <= now
                    );
                }
            }
            let n = self
                .stores
                .iter()
                .filter(|s| !matches!(s, Gone | Folder))
                .count();
            assert!(n <= m.limit);
        }
        // Somebody waits only as long as nobody could make room.
        if self.head().is_some() && !self.stores.contains(&Ending) {
            assert!(!self.stores.contains(&Live(0)));
            assert!(self.asked.contains(&true) || self.quiet == [None; 3]);
        }
        for &(k, _, end) in &self.tickets {
            if self.stores[k] != Starting {
                assert!(end > now);
                assert!(m.deadline().is_some_and(|d| d <= end));
            }
        }
        for k in 0..3 {
            if let Store::Live(n) = self.stores[k] {
                assert!(matches!(m.rows[&k],State::Open { leases, .. } if leases == n));
            }
        }
        assert_eq!(
            m.is_empty(),
            self.stores == [Gone; 3] && self.tickets.is_empty()
        );
    }
}

#[test]
fn every_short_schedule() {
    use Store::*;
    let start = Instant::now();
    for limit in [1, 2] {
        let mut layer = vec![(Machine::new(limit, GRACE), Model::default(), start)];
        for depth in 0..10 {
            let mut states = HashSet::new();
            let mut next = Vec::new();
            for (table, model, now) in layer {
                let mut visit = |m: Machine, expected: Model, t| {
                    for wake in [false, true] {
                        let (mut m, mut expected) = (m.clone(), expected.clone());
                        expected.check(&mut m, t, wake);
                        let seen = (m.clone(), expected.quiet, t);
                        if depth < 9 && states.insert(seen) {
                            next.push((m, expected, t));
                        }
                    }
                };
                // Jump to the next externally supplied deadline.
                if let Some(end) = table.deadline() {
                    assert!(end > now);
                    visit(table.clone(), model.clone(), end);
                }
                for k in 0..3 {
                    let mut m = table.clone();
                    let mut expected = model.clone();
                    if m.line.len() < 3 {
                        m.wait(k, depth, now + WAIT);
                        expected.tickets.push((k, depth, now + WAIT));
                        visit(m, expected, now);
                    }
                    if let Live(n) = model.stores[k] {
                        let (mut m, mut woken) = (table.clone(), model.clone());
                        m.acquire(&k);
                        woken.lease(k);
                        visit(m, woken, now);
                        let mut quiet = model.clone();
                        quiet.quiet[k] = match quiet.quiet[k] {
                            None if n > 0 => Some(depth as u64),
                            _ => None,
                        };
                        visit(table.clone(), quiet, now);
                    }
                    let mut m = table.clone();
                    let mut expected = model.clone();
                    let s = &mut expected.stores[k];
                    match *s {
                        Starting => {
                            let mut failed = table.clone();
                            failed.ended(&k);
                            failed.retain(|p, _| *p != k);
                            let mut f = model.clone();
                            f.stores[k] = Gone;
                            f.tickets.retain(|t| t.0 != k);
                            visit(failed, f, now);
                            m.opened(&k, now);
                            *s = Live(0);
                        }
                        Live(n) if n > 0 => {
                            m.release(&k, now);
                            expected.returned(k);
                        }
                        Ending | Folder => {
                            if *s == Ending {
                                let mut hung = table.clone();
                                hung.stuck(&k);
                                let mut f = model.clone();
                                f.stores[k] = Folder;
                                visit(hung, f, now);
                            }
                            m.ended(&k);
                            *s = Gone;
                        }
                        _ => continue,
                    }
                    visit(m, expected, now);
                }
            }
            layer = next;
        }
    }
}

fn busy(_: &usize, _: usize) -> Option<u64> {
    None
}

#[test]
fn a_stuck_folder_blocks_only_its_successor() {
    let mut m = Machine::new(1, GRACE);
    let t = Instant::now();
    m.wait(0, 0, t + WAIT);
    assert_eq!(m.next(t, busy), Some(Order::Open(0)));
    m.opened(&0, t);
    assert_eq!(m.next(t, busy), Some(Order::Attach(0, 0)));
    m.release(&0, t);
    m.wait(1, 1, t + WAIT);
    assert_eq!(m.next(t, busy), Some(Order::Close(0)));
    m.closing(&0);
    m.wait(0, 2, t + WAIT);
    assert_eq!(m.next(t, busy), None);
    m.stuck(&0);
    assert_eq!(m.next(t, busy), Some(Order::Stuck(2)));
    assert_eq!(m.next(t, busy), Some(Order::Open(1)));
    assert_eq!(m.waiting(&1).copied().collect::<Vec<_>>(), [1]);
    m.ended(&0);
}

#[test]
fn oldest_waiter_wins_and_the_rest_time_out() {
    let mut m = Machine::new(1, GRACE);
    let t = Instant::now();
    for k in 0..3 {
        m.wait(k, k, t + WAIT);
    }
    assert_eq!(m.next(t, busy), Some(Order::Open(0)));
    m.ended(&0);
    m.retain(|k, _| *k != 0);
    m.wait(0, 3, t + WAIT);
    assert_eq!(m.next(t, busy), Some(Order::Open(1)));
    assert_eq!(m.next(t + WAIT, busy), Some(Order::Busy(2)));
    assert_eq!(m.next(t + WAIT, busy), Some(Order::Busy(3)));
    m.opened(&1, t + WAIT);
    assert_eq!(m.next(t + WAIT, busy), Some(Order::Attach(1, 1)));
}

#[test]
fn capacity_asks_only_the_longest_idle_peers() {
    let mut m = Machine::new(2, GRACE);
    let t = Instant::now();
    for k in [0, 1] {
        m.wait(k, k, t + WAIT);
        assert_eq!(m.next(t, busy), Some(Order::Open(k)));
        m.opened(&k, t);
        assert_eq!(m.next(t, busy), Some(Order::Attach(k, k)));
    }
    let at_tip = |k: &usize, _: usize| Some(if *k == 1 { 3 } else { 7 });
    assert_eq!(m.next(t, at_tip), None, "nobody waits");
    m.wait(2, 2, t + WAIT);
    assert_eq!(m.next(t, busy), None);
    assert_eq!(m.next(t, at_tip), Some(Order::Park(1)));
    assert_eq!(m.next(t, at_tip), None, "asked once");
    m.release(&1, t);
    assert_eq!(m.next(t, at_tip), Some(Order::Close(1)));
    m.closing(&1);
    assert_eq!(m.next(t, at_tip), None);
    m.ended(&1);
    assert_eq!(m.next(t, at_tip), Some(Order::Open(2)));
}
