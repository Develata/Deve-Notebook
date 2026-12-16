use super::{EgWalkerText, Kind};
use deve_model::CharId;

#[cfg(feature = "testkit")]
thread_local! {
    static SLOT_QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

impl EgWalkerText {
    /// Replaces `out` with the characters strictly between the anchors
    /// in FugueMax order. Each flag is visibility in the applied version.
    /// `None` denotes the start (left) or end (right) of the full order.
    ///
    /// The replica must be sound. Any supplied anchors must be visible
    /// and the left anchor must precede the right anchor.
    ///
    /// With a walker rooted at the empty prefix, the query seeks to the
    /// anchors and visits only the slot's records. A later base can omit
    /// hidden characters anywhere in the slot. In that case, or when no
    /// walker is retained, the query reconstructs the walker from the
    /// empty prefix, sharing the event store and using its final effect
    /// counts. The temporary walker is discarded after the query.
    pub fn order_in_slot(
        &self,
        left: Option<CharId>,
        right: Option<CharId>,
        out: &mut Vec<(CharId, bool)>,
    ) {
        #[cfg(feature = "testkit")]
        SLOT_QUERIES.with(|c| c.set(c.get().saturating_add(1)));

        let number = |id: CharId| {
            let op = self.store.find(&id.op).expect("slot anchor must exist");
            let r = self.store.rec(op);
            assert!(r.kind == Kind::Insert && id.offset < r.len, "slot anchor");
            r.chars_start + id.offset
        };
        let left = left.map(number);
        let right = right.map(number);
        let rebuilt;
        let walker = match self.walker.as_ref().or(self.retained.as_ref()) {
            Some(w) if w.base() == 0 => w,
            _ => {
                (rebuilt, _) = self
                    .rebuild(0)
                    .expect("sound replica can rebuild full order");
                &rebuilt
            }
        };
        out.clear();
        walker.order_in_slot(&self.store, left, right, out);
    }

    /// Cumulative slot calls on the current thread, across all replicas.
    /// Compare around a command to observe queries on its temporary views.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn order_in_slot_calls() -> u64 {
        SLOT_QUERIES.with(std::cell::Cell::get)
    }
}
