//! Peer intake uses the product transaction, admission log and fixpoint.
//! Only new non-admissions need room. A withheld slot consumes slice
//! budget but leaves no original, dependency, hold or notification.
//! Reoffer it with signature verification as for any unseen frame.
use super::{Clock, CommitInfo, DeliverySliceLimits, Pending, Result, Store};
use crate::Response;

impl Pending {
    /// Provisional peer intake limits. Local delivery ignores them.
    pub const PEER_LIMITS: Self = Self {
        rows: 1024,
        bytes: 32 << 20,
    };
    pub(super) fn fits(self, len: usize, cap: Self) -> bool {
        self.rows < cap.rows
            && self
                .bytes
                .checked_add(len as u64)
                .is_some_and(|n| n <= cap.bytes)
    }
}

/// One original and its untrusted display timestamp.
#[derive(Clone, Copy, Debug)]
pub struct PeerFrame<'a> {
    /// Complete original, including signature.
    pub wire: &'a [u8],
    /// The sender's recorded milliseconds, including absence.
    pub received: Option<u64>,
}

/// The committed prefix. No outcome exists for an unreached slot.
#[derive(Debug, Eq, PartialEq)]
pub struct PeerSlice {
    /// Number consumed, including withheld frames.
    pub consumed: usize,
    /// One per consumed slot. None means withheld for lack of room.
    pub slots: Vec<Option<Response>>,
    /// All first admissions in order, including wake-ups.
    pub commit: Option<CommitInfo>,
}
impl Store {
    /// Deliver at most one writer slice. The clock dates the commit only.
    pub fn deliver_peer_slice(
        &mut self,
        frames: &[PeerFrame<'_>],
        caps: Pending,
        limits: DeliverySliceLimits,
        clock: Clock<'_>,
    ) -> Result<PeerSlice> {
        let (slots, commit) = self.product_prefix(
            frames,
            limits,
            clock,
            |f| f.wire.len(),
            |engine, f| engine.peer(*f, caps),
        )?;
        Ok(PeerSlice {
            consumed: slots.len(),
            slots,
            commit,
        })
    }
}
