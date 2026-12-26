//! Fixed-size A3 counters. A batch merges once, never across a sink call.

use super::{Arc, Cell, Observations, Ordering, ReplayCounters, SUSPENDED, Shared, walk_delta};
use std::sync::Weak;

/// Historical work in one kind of view operation.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewBatchCounts {
    /// Loads returning a replica or updates returning a valid proof.
    pub completed: u64,
    /// Events passed to the replica after target and visibility filtering.
    pub fed: u64,
    /// Stage 3 predicate calls on stored rows.
    pub predicates: u64,
    /// Kernel admission judgments on historical events.
    pub judgments: u64,
    /// Exact kernel past-walk visits.
    pub past_walk_steps: u64,
    /// D114 stored Undo cover work, not an admission test.
    pub stored_cover_steps: u64,
}

impl std::ops::AddAssign for ViewBatchCounts {
    fn add_assign(&mut self, rhs: Self) {
        self.completed += rhs.completed;
        self.fed += rhs.fed;
        self.predicates += rhs.predicates;
        self.judgments += rhs.judgments;
        self.past_walk_steps += rhs.past_walk_steps;
        self.stored_cover_steps += rhs.stored_cover_steps;
    }
}

/// Loads in the writer's cut, loads in read cuts and incremental updates.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ViewReplay {
    /// Command-side view materialization.
    pub command_load: ViewBatchCounts,
    /// Committed-snapshot view materialization.
    pub read_load: ViewBatchCounts,
    /// Applying a commit to an existing view.
    pub view_update: ViewBatchCounts,
}

// Sample deltas only across synchronous log decoding or a single update's
// stored_admitted call. No user callback, candidate check or sink in either
// interval. Thread local like the decoder hook, scoped per store by Batch.
thread_local! {
    static PREDICATES: Cell<u64> = const { Cell::new(0) };
}

pub(super) fn predicate() {
    PREDICATES.set(PREDICATES.get().wrapping_add(1));
}

#[derive(Clone)]
pub(in crate::store) struct Observer(Weak<Shared>);

impl Observations {
    pub(in crate::store) fn view_observer(&self) -> Observer {
        Observer(Arc::downgrade(&self.shared))
    }

    pub(in crate::store) fn command_load(&self) -> Batch {
        Batch::new(Some(self.shared.clone()), Kind::Command)
    }
}

impl Observer {
    pub(in crate::store) fn read_load(&self) -> Batch {
        self.start(Kind::Read)
    }

    pub(in crate::store) fn update(&self) -> Batch {
        self.start(Kind::Update)
    }

    fn start(&self, kind: Kind) -> Batch {
        // An update may start after close. The normal read must report that error.
        Batch::new(self.0.upgrade(), kind)
    }
}

#[derive(Clone, Copy)]
enum Kind {
    Command,
    Read,
    Update,
}

pub(in crate::store) struct Batch {
    owner: Option<Arc<Shared>>,
    kind: Kind,
    // One synchronous batch. The row decoder and kernel closure both
    // borrow it, without an alias to either the replica or the sink.
    fed: Cell<u64>,
    predicates: Cell<u64>,
}

impl Batch {
    fn new(shared: Option<Arc<Shared>>, kind: Kind) -> Self {
        Self {
            owner: shared.filter(|s| s.enabled.load(Ordering::Relaxed) && !SUSPENDED.get()),
            kind,
            fed: Cell::default(),
            predicates: Cell::default(),
        }
    }

    pub(in crate::store) fn feed(&self) {
        self.fed.set(self.fed.get() + 1);
    }

    pub(in crate::store) fn mark(&self) -> u64 {
        PREDICATES.get()
    }

    pub(in crate::store) fn decoded(&self, mark: u64) {
        self.predicates
            .set(self.predicates.get() + PREDICATES.get().wrapping_sub(mark));
    }

    pub(in crate::store) fn finish(
        self,
        before: ReplayCounters,
        after: ReplayCounters,
        completed: bool,
    ) {
        let Some(owner) = self.owner else { return };
        let counts = ViewBatchCounts {
            completed: u64::from(completed),
            fed: self.fed.get(),
            predicates: self.predicates.get(),
            judgments: after.judgments - before.judgments,
            past_walk_steps: walk_delta(before, after).total(),
            stored_cover_steps: after.stored_cover_steps - before.stored_cover_steps,
        };
        let mut counters = owner.counters.lock().expect("A3 counters");
        let views = &mut counters.view_replay;
        let slot = match self.kind {
            Kind::Command => &mut views.command_load,
            Kind::Read => &mut views.read_load,
            Kind::Update => &mut views.view_update,
        };
        *slot += counts;
    }
}
