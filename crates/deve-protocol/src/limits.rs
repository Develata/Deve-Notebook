//! The signed wire limits (S2) and the host's shipped sizing (D137, from P6 part 9).
use deve_model::wire::{Limits, MESSAGE_BYTES};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
/// One 9 MiB reservation per host for the I/O thread's decode (D76).
/// For 2 MiB messages, `json_memory_bounds` counts both blocks during growth.
/// Below 128 KiB it adds 8 bytes and rounds up to 16 bytes (minimum 32).
/// At or above 128 KiB it adds 16 bytes and rounds up to 16 KiB pages.
/// A duplicate envelope with a long escaped key peaks at 8,404,992 bytes.
/// The test requires at least 64 KiB of headroom. The bound is on live blocks:
/// what the allocator keeps after a free, and the process's RSS, are measured
/// at part 9 on the real artifact (D68).
///
/// Drop the decoded call and scratch before waiting. Any retained job data
/// belongs to the connection's call budget.
pub const DECODE_PEAK_BYTES: u64 = 9 * MIB;
pub(crate) const REQUEST_BYTES: u32 = 16 << 20;
pub(crate) const PARTS: usize = 64;

/// Shared by admission and every session. Tests can lower the wire bounds.
#[derive(Clone, Debug)]
pub struct HostLimits {
    /// Exactly the values returned by hello.
    pub wire: Limits,
    /// Whether the host's engine accepts whole-text edits. Defaults to false and
    /// is not advertised in the hello limits.
    pub whole_text: bool,
    /// Simultaneous reservations, including disconnected jobs.
    pub connections: u32,
    /// Total bytes for [host_bytes](Self::host_bytes) and all connection
    /// reservations.
    pub connection_bytes: u64,
    /// Maximum outstanding tickets on one connection.
    pub calls: u32,
    /// Sum of original message lengths on one connection.
    pub call_bytes: u64,
    /// Streams a connection may have open. Part 9 keeps this and the two windows
    /// unless R2 forces less (`docs/work/2-p6-9.md`, section 4).
    pub subscriptions: u32,
    /// The window a stream is granted at most.
    pub window_max_bytes: u32,
    /// Sum of the windows of a connection's streams.
    pub window_total_bytes: u64,
    /// Pushes of one stream the host may build in one turn of its engine. Those
    /// of a run take one message at most together. Each commit's end registers
    /// a version, so one run takes less than a tenth of the host's 178 version
    /// slots; a round of full runs on 12 connections registers up to 192 and
    /// can turn them all over. Part 9 ran with 16. D137 names no value for it.
    pub run_pushes: u32,
    /// Codec read chunk, at most 16 KiB (D102).
    pub read_buffer_bytes: usize,
    /// Upgrade deadline on either end (D137 (4)).
    pub handshake_ms: u32,
    /// Time from upgrade to hello (D137 (4)).
    pub hello_ms: u32,
    /// Send and flush deadline per message (D137 (4)).
    pub write_ms: u32,
    /// Last usable upload number (never wraps).
    pub last_upload: u32,
}

impl Default for HostLimits {
    fn default() -> Self {
        let mut limits = Self {
            wire: Limits {
                message_bytes: MESSAGE_BYTES as u32,
                request_bytes: REQUEST_BYTES,
                part_bytes: 256 << 10,
                parts: PARTS as u32,
                assemblies_bytes: 64 * MIB,
                assembly_ms: 60_000,
                window_min_bytes: MESSAGE_BYTES as u32,
                // Part 9 keeps it: twice the largest request.
                snapshot_bytes: 32 * MIB,
                read_deadline_ms: 30_000,
            },
            whole_text: false,
            // D137 (1). Keep both the count and byte admission checks.
            connections: 12,
            connection_bytes: 0,
            calls: 8,
            call_bytes: 4 * MIB,
            subscriptions: 8,
            window_max_bytes: 4 * MIB as u32,
            window_total_bytes: 8 * MIB,
            run_pushes: 16,
            read_buffer_bytes: 16 * 1024,
            handshake_ms: 5_000,
            hello_ms: 10_000,
            write_ms: 30_000,
            last_upload: u32::MAX,
        };
        limits.connection_bytes =
            limits.host_bytes() + u64::from(limits.connections) * limits.reservation_bytes();
        limits
    }
}

impl HostLimits {
    /// What the codec keeps for one connection's input, also while it waits for
    /// the rest of a message. With the pinned codec and bytes 1.12, and with
    /// M the message limit and R = 16 KiB + 14 header bytes: unread lookahead
    /// is at most R, and above M+2R the BytesMut allocation can slide back or
    /// already fits, so the read buffer is at most 2(M+2R). The fragment
    /// collector is at most 2M. Split messages are dropped and automatic pongs
    /// flushed before the next read. Round up for handles and small
    /// allocations.
    pub fn inbound_bytes(&self) -> u64 {
        4 * u64::from(self.wire.message_bytes) + MIB
    }
    /// Maximum buffered frame bytes, excluding spare capacity.
    pub fn write_buffer_bytes(&self) -> u64 {
        u64::from(self.wire.message_bytes) + 64 * KIB
    }
    /// What the codec keeps for one connection's output: a Vec that grew from W
    /// keeps 2W.
    pub fn write_kept_bytes(&self) -> u64 {
        2 * self.write_buffer_bytes()
    }
    /// The old block a codec buffer holds beside its new one while it grows: at
    /// most W for the write buffer, M+2R for the read buffer and M for the
    /// collector. A buffer grows inside one poll, and every connection is polled
    /// on the one I/O thread, so a host holds one such block at a time. An
    /// answer's text, at most M, may still be alive beside the old write block
    /// while the next is encoded: at the shipped M, M + W is within
    /// [`DECODE_PEAK_BYTES`], which [`Self::host_bytes`] reserves at least.
    pub fn growth_bytes(&self) -> u64 {
        let read = u64::from(self.wire.message_bytes) + 2 * (16 * KIB + 14);
        self.write_buffer_bytes().max(read)
    }
    /// What a host reserves once, whatever its connections: the I/O thread
    /// either decodes a message or grows a buffer, never both (D76).
    pub fn host_bytes(&self) -> u64 {
        DECODE_PEAK_BYTES.max(self.growth_bytes())
    }
    /// Storage per connection, excluding what a host reserves once and the
    /// assembly payload budget.
    pub fn reservation_bytes(&self) -> u64 {
        let message = u64::from(self.wire.message_bytes);
        let handshake = 64 * KIB;
        let encoded_reply = message;
        // Slot, ticket, ID and queue bookkeeping in addition to job bytes.
        // Queued entries keep canonical bytes. Empty frames cost 3 JSON
        // bytes each and 4 canonical, up to one third more per connection.
        let calls = self
            .call_bytes
            .saturating_add(self.call_bytes / 3)
            .saturating_add(512 * u64::from(self.calls));
        let assembly_overhead = size_of::<crate::server::assembly::Assembler>() as u64;
        // Includes the identity and a simultaneous small session answer.
        let session = 64 * KIB;
        // The pushes of one run waiting for the transport, one message
        // together, and 512 bytes of bookkeeping for each: its page as the run
        // arrives (under 192) and its place in the queue (32), both with spare
        // capacity. Then what is remembered of pushes not yet acknowledged:
        // none is under 128 bytes and each takes 8, under 24 with spare
        // capacity and while a queue grows. A subscription's record, with the
        // growth of their list and the smallest buffer of its queue, is under
        // 1 KiB.
        let streams = message
            .saturating_add(512 * u64::from(self.run_pushes))
            .saturating_add(self.window_total_bytes / 4)
            // A list starts with room for four.
            .saturating_add(KIB * u64::from(self.subscriptions.max(4)));
        calls.saturating_add(
            handshake
                + self.inbound_bytes()
                + self.write_kept_bytes()
                + encoded_reply
                + streams
                + assembly_overhead
                + session,
        )
    }

    pub(crate) fn valid(&self) -> bool {
        let w = &self.wire;
        (1..=MESSAGE_BYTES as u32).contains(&w.message_bytes)
            && (1..=16384).contains(&self.read_buffer_bytes)
            && w.part_bytes > 0
            && w.parts <= PARTS as u32
            && w.request_bytes >= 4
            && w.request_bytes <= REQUEST_BYTES
            && w.request_bytes.div_ceil(w.part_bytes) <= w.parts
            && self.calls > 0
            && self.run_pushes > 0
            && self.call_bytes >= w.message_bytes.into()
            && self.reservation_bytes() != u64::MAX
    }
}
