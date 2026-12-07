//! Trusted replay's membership source and error boundary.

use crate::ReplayError;
use deve_model::OpId;

/// Membership in the replay past, the closure of an event's parents.
pub trait ReplayPast {
    /// Whether `candidate` is in the replay past of `event`.
    ///
    /// An `Err` passes through the entry unchanged: the entry answers that
    /// `LogCorrupt` as it is, with the `event` this method set.
    fn contains(&mut self, event: OpId, candidate: OpId) -> Result<bool, LogCorrupt>;
}

/// A stored event could not be materialized. Discard the replica on error.
#[derive(Clone, Copy, PartialEq, Eq, Debug, thiserror::Error)]
#[error("corrupt replay at {event:?}: {reason}")]
pub struct LogCorrupt {
    /// The event being replayed.
    pub event: OpId,
    /// The operation or lookup that could not proceed.
    pub reason: &'static str,
}

pub(crate) enum ApplyError {
    Admission(ReplayError),
    Materialize(&'static str),
    Membership(LogCorrupt),
}

impl From<ReplayError> for ApplyError {
    fn from(error: ReplayError) -> Self {
        Self::Admission(error)
    }
}

impl From<&'static str> for ApplyError {
    fn from(reason: &'static str) -> Self {
        Self::Materialize(reason)
    }
}

impl From<LogCorrupt> for ApplyError {
    fn from(error: LogCorrupt) -> Self {
        Self::Membership(error)
    }
}

impl ApplyError {
    pub(crate) fn admission(self) -> ReplayError {
        match self {
            Self::Admission(error) => error,
            Self::Materialize(reason) => panic!("validated materialization failed: {reason}"),
            Self::Membership(_) => unreachable!("admission owns its membership walk"),
        }
    }

    pub(crate) fn corrupt(self, event: OpId) -> LogCorrupt {
        let reason = match self {
            Self::Materialize(reason) => reason,
            Self::Membership(error) => return error,
            Self::Admission(_) => "replay reached an admission check",
        };
        LogCorrupt { event, reason }
    }
}

pub(crate) type Step<T> = Result<T, &'static str>;

#[derive(Clone, Copy)]
pub(crate) enum WalkSource {
    Cover,
    Revert,
    V4,
    Oracle,
}

#[cfg(feature = "testkit")]
pub use counters::{PastWalkSteps, ReplayCounters};

#[cfg(feature = "testkit")]
mod counters {
    /// Exact replay-past walk visits, by source.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct PastWalkSteps {
        /// Undo cover membership.
        pub cover: u64,
        /// Revert target membership.
        pub revert: u64,
        /// Tree creator visibility (V4).
        pub v4: u64,
        /// Text critical-prefix debug oracle.
        pub oracle: u64,
    }

    impl PastWalkSteps {
        /// The sum over all walk sources, saturating at `u64::MAX`.
        pub fn total(self) -> u64 {
            self.cover
                .saturating_add(self.revert)
                .saturating_add(self.v4)
                .saturating_add(self.oracle)
        }
    }

    /// Kernel replay diagnostics up to and including the latest attempt.
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub struct ReplayCounters {
        /// Admission predicates evaluated.
        pub judgments: u64,
        /// Exact replay-past walk visits per source.
        pub past_walk_steps: PastWalkSteps,
        /// Calls to the supplied membership source.
        pub past_questions: u64,
    }
}

/// Zero-sized in default builds. Diagnostics are outside replica equality.
#[derive(Clone, Default)]
pub(crate) struct ReplayMetrics(#[cfg(feature = "testkit")] pub(crate) ReplayCounters);

impl PartialEq for ReplayMetrics {
    fn eq(&self, _: &Self) -> bool {
        true
    }
}

impl Eq for ReplayMetrics {}

impl std::fmt::Debug for ReplayMetrics {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("..")
    }
}

impl ReplayMetrics {
    #[inline]
    pub(crate) fn judgment(&mut self) {
        #[cfg(feature = "testkit")]
        {
            self.0.judgments = self.0.judgments.saturating_add(1);
        }
    }

    #[inline]
    pub(crate) fn visit(&mut self, source: WalkSource) {
        #[cfg(feature = "testkit")]
        {
            let steps = &mut self.0.past_walk_steps;
            let count = match source {
                WalkSource::Cover => &mut steps.cover,
                WalkSource::Revert => &mut steps.revert,
                WalkSource::V4 => &mut steps.v4,
                WalkSource::Oracle => &mut steps.oracle,
            };
            *count = count.saturating_add(1);
        }
        #[cfg(not(feature = "testkit"))]
        let _ = source;
    }

    #[inline]
    pub(crate) fn question(
        &mut self,
        past: &mut dyn ReplayPast,
        event: OpId,
        candidate: OpId,
    ) -> Result<bool, LogCorrupt> {
        #[cfg(feature = "testkit")]
        {
            self.0.past_questions = self.0.past_questions.saturating_add(1);
        }
        past.contains(event, candidate)
    }
}
