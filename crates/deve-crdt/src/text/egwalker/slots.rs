use super::walker::Walker;
use super::{EgWalkerText, Kind};
use deve_model::{CharId, OpId};

#[cfg(feature = "testkit")]
thread_local! {
    static SLOT_QUERIES: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    static FULL_ORDER_REBUILDS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Consecutive characters of one insert, all visible or all hidden:
/// `offset..offset + len`, counted in Unicode scalars.
///
/// Where one run ends and the next begins depends on how the replica was
/// built. To compare two lists, expand them or join adjoining runs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SlotRun {
    /// The insert.
    pub op: OpId,
    /// First offset in the insert.
    pub offset: u32,
    /// Number of characters, never 0.
    pub len: u32,
    /// Visibility in the applied version.
    pub visible: bool,
}

/// The replica's full FugueMax order, for repeated slot queries.
///
/// Built by [`EgWalkerText::full_order`]. It borrows the replica's walker
/// when that walker is rooted at the empty prefix; otherwise it owns a
/// walker rebuilt once from the empty prefix, shared by every query on
/// the handle and dropped with it. The replica is never changed.
pub struct FullOrder<'a> {
    text: &'a EgWalkerText,
    rebuilt: Option<Walker>,
}

impl EgWalkerText {
    /// Replaces `out` with the characters strictly between the anchors
    /// in FugueMax order, as runs: one for each of the slot's records, so
    /// a run may continue the one before it. `None` denotes the start
    /// (left) or end (right) of the full order.
    ///
    /// The replica must be sound. Any supplied anchors must be visible
    /// and the left anchor must precede the right anchor.
    ///
    /// With a walker rooted at the empty prefix, the query seeks to the
    /// anchors and visits only the slot's records. A later base can omit
    /// hidden characters anywhere in the slot. In that case, or when no
    /// walker is retained, the query reconstructs the walker from the
    /// empty prefix, sharing the event store and using its final effect
    /// counts. The temporary walker is discarded after the query; use
    /// [`Self::full_order`] to answer several slots with one rebuild.
    ///
    /// # Panics
    ///
    /// If an anchor is not a visible character of the replica, if the
    /// anchors are out of order, or if the replica's event store cannot
    /// be replayed from the empty prefix (a corrupt replica).
    pub fn order_in_slot(
        &self,
        left: Option<CharId>,
        right: Option<CharId>,
        out: &mut Vec<SlotRun>,
    ) {
        self.full_order().order_in_slot(left, right, out);
    }

    /// The full order, rebuilt at most once for all queries on the handle.
    ///
    /// # Panics
    ///
    /// If the replica's event store cannot be replayed from the empty
    /// prefix (a corrupt replica).
    pub fn full_order(&self) -> FullOrder<'_> {
        let rebuilt = match self.walker.as_ref().or(self.retained.as_ref()) {
            Some(w) if w.base() == 0 => None,
            _ => {
                #[cfg(feature = "testkit")]
                FULL_ORDER_REBUILDS.with(|c| c.set(c.get().saturating_add(1)));
                let (walker, _) = self
                    .rebuild(0)
                    .expect("sound replica can rebuild full order");
                Some(walker)
            }
        };
        FullOrder {
            text: self,
            rebuilt,
        }
    }

    /// Cumulative slot queries on the current thread, across all replicas
    /// and handles. Compare around a command to observe its queries.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn order_in_slot_calls() -> u64 {
        SLOT_QUERIES.with(std::cell::Cell::get)
    }

    /// Cumulative full-order rebuilds on the current thread, by handles
    /// and by [`Self::order_in_slot`] alike.
    #[cfg(feature = "testkit")]
    #[doc(hidden)]
    pub fn full_order_rebuilds() -> u64 {
        FULL_ORDER_REBUILDS.with(std::cell::Cell::get)
    }
}

impl FullOrder<'_> {
    /// As [`EgWalkerText::order_in_slot`], on this handle's full order.
    ///
    /// # Panics
    ///
    /// If an anchor is not a visible character of the replica, or if the
    /// anchors are out of order.
    pub fn order_in_slot(
        &self,
        left: Option<CharId>,
        right: Option<CharId>,
        out: &mut Vec<SlotRun>,
    ) {
        #[cfg(feature = "testkit")]
        SLOT_QUERIES.with(|c| c.set(c.get().saturating_add(1)));

        let text = self.text;
        let number = |id: CharId| {
            let op = text.store.find(&id.op).expect("slot anchor must exist");
            let r = text.store.rec(op);
            assert!(r.kind == Kind::Insert && id.offset < r.len, "slot anchor");
            r.chars_start + id.offset
        };
        let left = left.map(number);
        let right = right.map(number);
        let walker = match &self.rebuilt {
            Some(w) => w,
            None => text
                .walker
                .as_ref()
                .or(text.retained.as_ref())
                .expect("full order keeps its walker"),
        };
        out.clear();
        walker.order_in_slot(&text.store, left, right, out);
    }
}
