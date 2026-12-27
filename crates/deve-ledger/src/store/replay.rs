//! Replay membership for one stored event, in the loader's transaction.

#[cfg(feature = "testkit")]
use super::Point;
use super::disk::{Key, Rows, Value};
use super::reach::{FrontierQuery, Index};
#[cfg(feature = "testkit")]
use super::testkit::{self, profile};
use super::{Result, StoreError};
use deve_crdt::{LogCorrupt, ReplayPast};
use deve_model::{Op, OpId};
use redb::ReadableTable;

pub(super) struct IndexedReplayPast<'a, T> {
    query: FrontierQuery<'a, T>,
    /// Questions answered with `true`.
    inside: u64,
    error: Option<StoreError>,
    #[cfg(feature = "testkit")]
    original: Option<(super::reach::Query<'a, T>, &'a Op)>,
}

impl<'a, T: ReadableTable<Key, Value>> IndexedReplayPast<'a, T> {
    pub(super) fn new(rows: &'a Rows<T>, op: &'a Op) -> Self {
        Self {
            query: FrontierQuery::new(rows, Index::R, &op.parents),
            inside: 0,
            error: None,
            #[cfg(feature = "testkit")]
            original: rows
                .pre_d78
                .then(|| (super::reach::Query::new(rows, Index::R), op)),
        }
    }

    /// How many of the ops asked about are in the event's past. After an
    /// accepted `Revert` of a tree: its targets. For the other tree ops it
    /// is not a size: an `Undo` takes over most of what an earlier one
    /// covers, and a judged move asks who created its nodes.
    pub(super) fn inside(&self) -> u64 {
        self.inside
    }

    pub(super) fn finish(
        self,
        result: std::result::Result<(), LogCorrupt>,
        kernel: &'static str,
    ) -> Result<()> {
        settle(self.error, result, kernel)
    }

    pub(super) fn judgment<A>(
        self,
        result: std::result::Result<A, LogCorrupt>,
        kernel: &'static str,
    ) -> Result<A> {
        #[cfg(feature = "testkit")]
        if let Err(error) = &result {
            testkit::judgment_error(error);
        }
        settle(self.error, result, kernel)
    }
}

/// A row's outcome: a failed index read ends the load even if the kernel
/// answered `Ok` (it propagates the failure today; this does not rely on it);
/// otherwise the kernel's `LogCorrupt` is `StoreCorrupt(kernel)`.
fn settle<T>(
    error: Option<StoreError>,
    result: std::result::Result<T, LogCorrupt>,
    kernel: &'static str,
) -> Result<T> {
    if let Some(error) = error {
        return Err(error);
    }
    result.map_err(|_| StoreError::StoreCorrupt(kernel))
}

impl<T: ReadableTable<Key, Value>> ReplayPast for IndexedReplayPast<'_, T> {
    fn contains(&mut self, event: OpId, candidate: OpId) -> std::result::Result<bool, LogCorrupt> {
        #[cfg(feature = "testkit")]
        super::crash::barrier(Point::ReplayIndexBefore);
        #[cfg(feature = "testkit")]
        let answer = profile::query(|| {
            let answer = match &self.original {
                Some((q, op)) => q.pre_d78_replay(op, candidate),
                None => self.query.replay(candidate),
            };
            let counts = self.query.take_work();
            let work =
                if testkit::counting_load() || testkit::counting_judgment() || profile::active() {
                    counts
                } else {
                    Default::default()
                };
            testkit::replay_past_read(event, candidate, work);
            (answer, work)
        });
        #[cfg(not(feature = "testkit"))]
        let answer = self.query.replay(candidate);
        self.inside += u64::from(matches!(answer, Ok(true)));
        answer.map_err(|error| {
            // The kernel propagates the failed lookup. Preserve its store
            // error, including redb failures and P2b's missing-row reason.
            self.error.get_or_insert(error);
            LogCorrupt {
                event,
                reason: "replay past index",
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn corrupt() -> std::result::Result<(), LogCorrupt> {
        Err(LogCorrupt {
            event: OpId([1; 32]),
            reason: "test",
        })
    }

    #[test]
    fn settle_every_combination() {
        let index = || Some(StoreError::StoreCorrupt("reach_R_op"));
        assert!(settle(None, Ok(()), "text replay").is_ok());
        assert!(matches!(
            settle(None, corrupt(), "text replay"),
            Err(StoreError::StoreCorrupt("text replay"))
        ));
        assert!(matches!(
            settle(index(), corrupt(), "tree replay"),
            Err(StoreError::StoreCorrupt("reach_R_op"))
        ));
        // The case no kernel reaches today: the index read failed, the
        // kernel answered `Ok`.
        assert!(matches!(
            settle(index(), Ok(()), "tree replay"),
            Err(StoreError::StoreCorrupt("reach_R_op"))
        ));
    }
}
