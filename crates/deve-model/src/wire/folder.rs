//! Device-local methods. None is an op, a request, or a receipt.
use super::*;

object! { FolderForget {
    id: [u8;16],
    yes: bool,
} }

object! { FolderConfirmation {
    old: Vec<Bytes>,
    publishes: Vec<Bytes>,
    incomplete: bool,
} }

object! { FolderStatusResult {
    id: [u8;16],
    path: Bytes,
    author: ActorId,
    exchange: bool,
    identity: bool,
    can_ask: bool,
    code: Option<ErrorCode>,
} }
