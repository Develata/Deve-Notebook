//! CLI host startup. The Unix driver supplies time, endpoint polls and drained
//! child reports to the pure decision table.

#[cfg(unix)]
mod command;
#[cfg(unix)]
pub use command::{Host, host_command, repo_to_hex};

#[cfg(unix)]
mod run;
#[cfg(unix)]
pub use run::{Config, Env, StartError, start, start_after};

mod decision;
pub use decision::step;

/// Path for the driver's UnixStream::connect call.
#[cfg(unix)]
pub use crate::endpoint::socket_path;

use std::process::ExitStatus;

use deve_model::wire::{PipeEvent, StartFailure};

/// Inputs combined at one decision point, including simultaneous events.
#[derive(Clone, Debug, Default)]
pub struct Observation {
    /// New endpoint result, if any.
    pub poll: Option<Poll>,
    /// Snapshot of the sole child. EOF alone leaves the child alive.
    pub child: Child,
    /// The single start deadline has been reached.
    pub deadline: bool,
    /// Whether the caller's backoff timer is still running.
    pub backoff_running: bool,
}

/// Outcome of contacting the endpoint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Poll {
    /// Valid hello completed by the deadline (including equality).
    HelloByDeadline,
    /// A definitive rejection in step 2.
    Final(FinalError),
    /// No endpoint.
    Missing,
    /// ECONNREFUSED.
    Refused,
    /// Disconnected before the hello reply.
    Disconnected,
    /// The same, by a host that ends because it found its store damaged.
    StoreDamaged,
    /// HTTP 503.
    ConnectionLimit,
}

/// Step 2 errors that must never cause a replacement.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FinalError {
    /// Peer identity.
    Peer,
    /// Protocol version.
    Version,
    /// Required capability.
    Capability,
    /// Repository or database instance.
    Repository,
}

/// The latest report belongs to this attempt, including after pipe EOF.
#[derive(Clone, Debug, Default)]
pub enum Child {
    /// No child and no new exit.
    #[default]
    None,
    /// Still alive, with the most recent report, if any.
    Alive(Option<PipeEvent>),
    /// Newly reaped, after draining all reports. Supply exactly once.
    Reaped(ExitStatus, Option<PipeEvent>),
}

/// State retained across attempts under one deadline.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct State {
    locked: bool,
    last_poll_full: bool,
    unexpected: u8,
    awaiting_poll: Option<ExitStatus>,
    last: TimeoutReason,
}

/// Explanation for the CLI's own timeout.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TimeoutReason {
    /// No progress or exit has been observed.
    #[default]
    NoProgress,
    /// Store opening.
    Opening,
    /// Listening, without a successful hello yet.
    Ready,
    /// Most recent child exit, including signal termination.
    Exit(ExitStatus),
    /// The last endpoint poll got HTTP 503.
    ConnectionLimit,
}

/// Action for the driver. A report or `Done` terminates this start.
#[derive(Debug, PartialEq, Eq)]
pub enum Decision {
    /// Connected to whichever host answered.
    Done,
    /// Report a definitive endpoint error.
    Final(FinalError),
    /// Relay the complete failed pipe report.
    Failed(StartFailure),
    /// A remembered lock refusal takes precedence over ordinary timeouts.
    DeviceLocked,
    /// Deadline expired.
    HostStartTimeout(TimeoutReason),
    /// Two consecutive unexpected exits without an answering host.
    HostDied(ExitStatus),
    /// Observe again without spawning or restarting the timer.
    Poll,
    /// Begin backoff and keep watching the endpoint.
    StartBackoff,
    /// Start exactly one child.
    Spawn,
}
