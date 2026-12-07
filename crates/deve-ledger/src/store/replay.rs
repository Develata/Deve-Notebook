//! Replay membership for one stored event, in the loader's transaction.

use super::disk::{Key, Rows, Value};
use super::reach::{Index, Query};
#[cfg(feature = "testkit")]
use super::testkit::{self, profile};
use super::{Result, StoreError};
use deve_crdt::{LogCorrupt, ReplayPast};
use deve_model::{Op, OpId};
use redb::ReadableTable;

pub(super) struct IndexedReplayPast<'a, T> {
    rows: &'a Rows<T>,
    op: &'a Op,
    error: Option<StoreError>,
}

impl<'a, T> IndexedReplayPast<'a, T> {
    pub(super) fn new(rows: &'a Rows<T>, op: &'a Op) -> Self {
        Self {
            rows,
            op,
            error: None,
        }
    }

    pub(super) fn finish(
        self,
        result: std::result::Result<(), LogCorrupt>,
        kernel: &'static str,
    ) -> Result<()> {
        result.map_err(|_| self.error.unwrap_or(StoreError::StoreCorrupt(kernel)))
    }
}

impl<T: ReadableTable<Key, Value>> ReplayPast for IndexedReplayPast<'_, T> {
    fn contains(&mut self, event: OpId, candidate: OpId) -> std::result::Result<bool, LogCorrupt> {
        let query = Query::new(self.rows, Index::R);
        #[cfg(feature = "testkit")]
        let query = if testkit::counting_load() || profile::active() {
            query.measured()
        } else {
            query
        };
        #[cfg(feature = "testkit")]
        let answer = profile::query(|| {
            let answer = query.member(self.op, candidate);
            let work = query.work();
            testkit::replay_past_read(work);
            (answer, work)
        });
        #[cfg(not(feature = "testkit"))]
        let answer = query.member(self.op, candidate);
        answer.map_err(|error| {
            // The kernel propagates the failed lookup. Preserve its store
            // error, including redb failures and P2b's missing-row reason.
            self.error = Some(error);
            LogCorrupt {
                event,
                reason: "replay past index",
            }
        })
    }
}
