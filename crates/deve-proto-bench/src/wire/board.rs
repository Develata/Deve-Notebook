//! Which committed ops the viewers have published, and which answered commands
//! still wait for that. A command counts as resolved only once a viewer has
//! published its op: until then a generator that took the published version
//! would lose its own edit from its view. The answer and the push that names
//! the op come in either order.

use crate::spike2::shared::{Class, Shared};
use deve_model::OpId;
use std::{
    collections::{HashMap, VecDeque, hash_map::Entry},
    sync::{Mutex, atomic::Ordering},
    time::Instant,
};

/// Arrivals that no answer has named yet: the newest this many.
const KEEP: usize = 1 << 16;

/// An answered, committed command whose op is not yet published.
#[derive(Clone, Copy)]
pub(super) struct Open {
    pub client: u16,
    pub class: Class,
    pub scheduled: Instant,
    pub sent: Instant,
}

/// One send-to-viewer latency.
pub(super) struct Viewed {
    pub class: Class,
    pub scheduled: Instant,
    pub from_scheduled_ns: u64,
    pub from_sent_ns: u64,
    /// The push surfaced after a call of its connection, so the time includes
    /// that call.
    pub behind_call: bool,
}

#[derive(Default)]
struct Inner {
    arrived: HashMap<OpId, (Instant, bool)>,
    order: VecDeque<OpId>,
    waiting: HashMap<OpId, Open>,
    viewed: Vec<Viewed>,
}

impl Inner {
    fn viewed(&mut self, open: &Open, at: Instant, behind_call: bool) {
        self.viewed.push(Viewed {
            class: open.class,
            scheduled: open.scheduled,
            from_scheduled_ns: ns(at, open.scheduled),
            from_sent_ns: ns(at, open.sent),
            behind_call,
        });
    }
}

fn ns(at: Instant, since: Instant) -> u64 {
    at.saturating_duration_since(since).as_nanos() as u64
}

#[derive(Default)]
pub(super) struct Board(Mutex<Inner>);

impl Board {
    /// A viewer got `op` in a push at `at`.
    pub fn published(&self, sh: &Shared, op: OpId, at: Instant, behind_call: bool) {
        let mut inner = self.0.lock().expect("board");
        if let Some(open) = inner.waiting.remove(&op) {
            inner.viewed(&open, at, behind_call);
            sh.resolved[usize::from(open.client)].fetch_add(1, Ordering::SeqCst);
        } else if let Entry::Vacant(first) = inner.arrived.entry(op) {
            // Every later push names a head again: the first one is the time.
            first.insert((at, behind_call));
            inner.order.push_back(op);
            if inner.order.len() > KEEP
                && let Some(old) = inner.order.pop_front()
            {
                inner.arrived.remove(&old);
            }
        }
    }

    /// The answer of a command named `op` as what it committed.
    pub fn committed(&self, sh: &Shared, op: OpId, open: Open) {
        let mut inner = self.0.lock().expect("board");
        if let Some((at, behind_call)) = inner.arrived.remove(&op) {
            inner.viewed(&open, at, behind_call);
            sh.resolved[usize::from(open.client)].fetch_add(1, Ordering::SeqCst);
        } else {
            inner.waiting.insert(op, open);
        }
    }

    /// The samples, and how many committed ops no viewer published.
    pub fn take(&self) -> (Vec<Viewed>, usize) {
        let mut inner = self.0.lock().expect("board");
        (std::mem::take(&mut inner.viewed), inner.waiting.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::spike2::{harness::RunParams, worker};
    use std::time::Duration;

    #[test]
    fn a_command_resolves_once_its_op_is_published_in_either_order() {
        let sh = worker::start(&RunParams::plan(0), Vec::new(), 1);
        let resolved = || sh.resolved[0].load(Ordering::SeqCst);
        let board = Board::default();
        let now = Instant::now();
        let open = Open {
            client: 0,
            class: Class::Keystroke,
            scheduled: now,
            sent: now,
        };
        let (first, second) = (OpId([1; 32]), OpId([2; 32]));
        board.committed(&sh, first, open);
        assert_eq!(resolved(), 0, "answered, not yet published");
        board.published(&sh, first, Instant::now(), false);
        assert_eq!(resolved(), 1);
        let soon = |ms| now + Duration::from_millis(ms);
        board.published(&sh, second, soon(1), true);
        board.published(&sh, second, soon(5), false);
        assert_eq!(resolved(), 1, "published, not yet answered");
        board.committed(&sh, second, open);
        assert_eq!(resolved(), 2);
        // A head is named again by every later push until it is succeeded.
        board.published(&sh, first, Instant::now(), false);
        assert_eq!(resolved(), 2);
        let (viewed, unpublished) = board.take();
        assert_eq!((viewed.len(), unpublished), (2, 0));
        assert!(!viewed[0].behind_call && viewed[1].behind_call);
        assert_eq!(viewed[1].from_scheduled_ns, 1_000_000, "the first push");
    }
}
