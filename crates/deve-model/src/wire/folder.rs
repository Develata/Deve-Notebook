//! Device-local methods. None is an op, a request, or a receipt.
use super::*;

/// Maximum number of entries in one folder listing.
pub const FOLDER_ROWS: usize = 32;
/// Maximum bytes of content in one folder reply, before encoding.
pub const FOLDER_BYTES: usize = 65_536;

object! { FolderAttach {
    path: Bytes,
    yes: bool,
    expected: Option<[u8;32]>,
} }

object! { FolderAttachment {
    id: Option<[u8;16]>,
    incoming: u64,
    outgoing: u64,
    equal: u64,
    blocked: u64,
    missing: u64,
    identity: bool,
    stamp: [u8;32],
} }

object! { FolderDetached {
    id: [u8;16],
} }

object! { FolderGrant {
    device: Option<SignerKey>,
    author: Option<ActorId>,
} }

object! { FolderIssue {
    deveignore_line: Option<u64>,
} }

object! { FolderTrial {
    filesystem: Bytes,
    operation: Bytes,
} }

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
    deveignore_line: Option<u64>,
    system: Option<u32>,
    scanning: bool,
    watcher: bool,
    since: Option<u64>,
    last_scan: Option<u64>,
    problems: u64,
    candidates: u64,
    largest: Option<Bytes>,
    largest_size: u64,
    holder: Option<u32>,
    changed: Option<u64>,
    recognised: Option<u64>,
    missing: Option<u64>,
} }

object! { FolderScanResult {
    candidates: u64,
} }

object! { FolderScan {
    full: bool,
} }

object! { FolderPath {
    path: Bytes,
} }

object! { FolderTarget {
    doc: Option<NodeId>,
} }

object! { FolderOffset {
    offset: u64,
} }

object! { FolderProblem {
    doc: Option<NodeId>,
    path: Option<Bytes>,
    code: Option<ErrorCode>,
    system: Option<u32>,
    missing: bool,
    since: Option<u64>,
} }

object! { FolderProblemPage {
    problems: Vec<FolderProblem>,
    next: Option<u64>,
} }

object! { FolderCopy {
    doc: Option<NodeId>,
    key: Bytes,
} }

object! { FolderKeptItem {
    id: FolderCopy,
    bytes: u64,
} }

object! { FolderKeptPage {
    copies: Vec<FolderKeptItem>,
    next: Option<u64>,
} }

object! { FolderExport {
    copy: FolderCopy,
    offset: u64,
} }

object! { FolderBlock {
    data: Bytes,
    stamp: [u8;32],
    next: Option<u64>,
} }

object! { FolderCandidate {
    branch: BranchId,
    doc: NodeId,
    time: Option<u64>,
    reason: Bytes,
} }

object! { FolderCandidatePage {
    candidates: Vec<FolderCandidate>,
    next: Option<u64>,
} }

object! { FolderShowCandidate {
    branch: BranchId,
    offset: u64,
} }

object! { FolderMarkId {
    doc: NodeId,
    number: u64,
    stamp: [u8;32],
} }

object! { FolderMark {
    id: FolderMarkId,
    start: u64,
    end: u64,
    reason: Bytes,
} }

object! { FolderMarks {
    saved_over: bool,
    offset: u64,
} }

object! { FolderMarkPage {
    marks: Vec<FolderMark>,
    next: Option<u64>,
} }

object! { FolderShowMark {
    id: FolderMarkId,
    offset: u64,
} }
