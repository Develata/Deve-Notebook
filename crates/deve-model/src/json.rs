//! Strict deve.v1 JSON. The transport owns size, binary messages and in-flight IDs.
//! Pass text to [parse_call], check the ID, then [Envelope::method], mark the
//! [class](crate::wire::Method::class) and finally [Pending::decode].
//! The client uses [incoming] and [ResultMessage::decode].

pub(crate) mod decode;
pub(crate) mod encode;
mod message;
pub(crate) mod parse;

pub use crate::wire::command::{Scratch, read_splices as splices};
pub(crate) use decode::{Decode, Failure, Result};
pub use encode::{Encode, Outgoing};
pub use message::{
    Envelope, Incoming, Pending, Refusal, ResultMessage, incoming, parse_call, pipe,
};
pub(crate) use parse::{Object, Raw, choice};

/// Parameters of step 10, supplied by the caller for each call.
#[derive(Clone, Copy, Debug)]
pub struct Options {
    /// Minimum stream window in bytes advertised by hello.
    pub window_min_bytes: u32,
    /// Whether whole-text edits are supported.
    pub whole_text: bool,
}

mod sync;

impl Default for Options {
    fn default() -> Self {
        Self {
            window_min_bytes: crate::wire::MESSAGE_BYTES as u32,
            whole_text: false,
        }
    }
}
