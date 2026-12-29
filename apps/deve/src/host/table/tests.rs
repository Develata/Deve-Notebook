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
}

impl Model {
    fn check(&mut self, m: &mut Machine, now: Instant) {
        use Order::*;
        use Store::*;
        while let Some(order) = m.next(now) {
            match order {
                Open(k) => {
                    assert_eq!(self.stores[k], Gone, "predecessor");
                    let first = self
                        .tickets
                        .iter()
                        .find(|(p, _, _)| self.stores[*p] == Gone)
                        .unwrap();
                    assert_eq!(k, first.0, "newcomer passed the line");
                    self.stores[k] = Starting;
                }
                Close(k) => {
                    assert_eq!(self.stores[k], Live(0), "closed with a lease");
                    self.stores[k] = Ending;
                }
                Attach(k, id) => {
                    let Live(n) = &mut self.stores[k] else {
                        panic!("not ready")
                    };
                    *n += 1;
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
        for depth in 0..8 {
            let mut states = HashSet::new();
            let mut next = Vec::new();
            for (table, model, now) in layer {
                let mut visit = |mut m: Machine, mut expected: Model, t| {
                    expected.check(&mut m, t);
                    if depth < 7 && states.insert((m.clone(), t)) {
                        next.push((m, expected, t));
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
                            *s = Live(n - 1);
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

#[test]
fn a_stuck_folder_blocks_only_its_successor() {
    let mut m = Machine::new(1, GRACE);
    let t = Instant::now();
    m.wait(0, 0, t + WAIT);
    assert_eq!(m.next(t), Some(Order::Open(0)));
    m.opened(&0, t);
    assert_eq!(m.next(t), Some(Order::Attach(0, 0)));
    m.release(&0, t);
    m.wait(1, 1, t + WAIT);
    assert_eq!(m.next(t), Some(Order::Close(0)));
    m.wait(0, 2, t + WAIT);
    assert_eq!(m.next(t), None);
    m.stuck(&0);
    assert_eq!(m.next(t), Some(Order::Stuck(2)));
    assert_eq!(m.next(t), Some(Order::Open(1)));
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
    assert_eq!(m.next(t), Some(Order::Open(0)));
    m.ended(&0);
    m.retain(|k, _| *k != 0);
    m.wait(0, 3, t + WAIT);
    assert_eq!(m.next(t), Some(Order::Open(1)));
    assert_eq!(m.next(t + WAIT), Some(Order::Busy(2)));
    assert_eq!(m.next(t + WAIT), Some(Order::Busy(3)));
    m.opened(&1, t + WAIT);
    assert_eq!(m.next(t + WAIT), Some(Order::Attach(1, 1)));
}
