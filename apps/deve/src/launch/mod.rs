//! CLI host startup. The Unix driver supplies time, endpoint polls and drained
//! child reports to the pure decision table.

#[cfg(unix)]
mod command;
#[cfg(unix)]
pub use command::{host_command, repo_to_hex};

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
    StoreLocked,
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

/// A repository descriptor as argv text: the root's **public** key then the
/// nonce, 48 bytes as 96 lowercase hexadecimal digits (B2). Both are public
/// (`RepoId` is their hash), so argv may carry them; no secret ever does.
pub fn descriptor_to_hex(descriptor: &deve_ledger::Descriptor) -> String {
    use std::fmt::Write;
    let mut text = String::with_capacity(96);
    for byte in descriptor.root_key.0.iter().chain(&descriptor.nonce) {
        write!(text, "{byte:02x}").unwrap();
    }
    text
}

/// Parses [`descriptor_to_hex`]'s text. Only the shape is judged here: whether
/// the key is valid and the pair hashes to the pin is the store's to decide.
pub fn descriptor_from_hex(text: &str) -> Result<deve_ledger::Descriptor, &'static str> {
    if text.len() != 96 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("expected 96 hexadecimal digits");
    }
    let mut bytes = [0u8; 48];
    for (i, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap();
    }
    let (root, nonce) = bytes.split_at(32);
    Ok(deve_ledger::Descriptor {
        root_key: deve_model::SignerKey(root.try_into().unwrap()),
        nonce: nonce.try_into().unwrap(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn descriptor_text_round_trips_and_rejects_bad_shapes() {
        let descriptor = deve_ledger::Descriptor {
            root_key: deve_model::SignerKey([0xab; 32]),
            nonce: [0x01; 16],
        };
        let text = descriptor_to_hex(&descriptor);
        assert_eq!(text.len(), 96);
        assert_eq!(&text[..4], "abab");
        assert_eq!(&text[64..], "01".repeat(16));
        assert_eq!(descriptor_from_hex(&text), Ok(descriptor));
        assert!(descriptor_from_hex(&text[..95]).is_err());
        assert!(descriptor_from_hex(&format!("{text}0")).is_err());
        assert!(descriptor_from_hex(&text.replacen("ab", "zz", 1)).is_err());
        assert!(descriptor_from_hex("").is_err());
        // A multibyte character must not be sliced mid-way.
        assert!(descriptor_from_hex(&"é".repeat(48)).is_err());
    }
}
