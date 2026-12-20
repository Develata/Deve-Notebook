//! Signed wire limits and provisional host sizing (P6 part 9).
use deve_model::wire::{Limits, MESSAGE_BYTES};

const KIB: u64 = 1024;
const MIB: u64 = 1024 * KIB;
pub(crate) const PARTS: usize = 64;

/// Shared by admission and every session. Tests can lower the wire bounds.
#[derive(Clone, Debug)]
pub struct HostLimits {
    /// Exactly the values returned by hello.
    pub wire: Limits,
    /// Simultaneous reservations, including disconnected jobs.
    pub connections: u32,
    /// Total bytes available for those reservations.
    pub connection_bytes: u64,
    /// Maximum outstanding tickets on one connection.
    pub calls: u32,
    /// Sum of original message lengths on one connection.
    pub call_bytes: u64,
    /// Last usable upload number (never wraps).
    pub last_upload: u32,
}

impl Default for HostLimits {
    fn default() -> Self {
        Self {
            wire: Limits {
                message_bytes: MESSAGE_BYTES as u32,
                request_bytes: 16 << 20,
                part_bytes: 256 << 10,
                parts: PARTS as u32,
                assemblies_bytes: 64 * MIB,
                assembly_ms: 60_000,
                window_min_bytes: MESSAGE_BYTES as u32,
                // Provisional until part 9, as are the connection and call budgets.
                snapshot_bytes: 32 * MIB,
                read_deadline_ms: 30_000,
            },
            connections: 4,
            connection_bytes: 192 * MIB,
            calls: 8,
            call_bytes: 4 * MIB,
            last_upload: u32::MAX,
        }
    }
}

impl HostLimits {
    /// Requested storage per admitted connection. Assembly payload is separate.
    pub fn reservation_bytes(&self) -> u64 {
        let message = u64::from(self.wire.message_bytes);
        let handshake = 64 * KIB;
        // tungstenite 0.30, bytes 1.12. Drop split messages and flush
        // automatic pongs before the next read. With R = 16 KiB + 14
        // header bytes, unread lookahead <= R. Above M+2R the
        // BytesMut allocation can slide back or already fits. Doubling
        // therefore costs <= 3(M+2R) old + new. The fragment collector
        // costs <= 2M, or 3M during its own growth when the read allocation
        // is stable. Round up for handles and small allocations.
        let inbound = 5 * message + MIB;
        let decode = 20 * MIB;
        let write_buffer = message + 64 * KIB;
        // FrameCodec limits length, then calls Vec::reserve. A growth
        // can hold the old W and a new 2W at once, including spare capacity.
        let write_growth = 2 * write_buffer;
        let encoded_reply = message;
        // Slot, ticket, ID and queue bookkeeping in addition to job bytes.
        let calls = self.call_bytes.saturating_add(512 * u64::from(self.calls));
        let assembly_overhead = size_of::<crate::server::assembly::Assembler>() as u64;
        // Includes the identity and a simultaneous small session answer.
        let session = 64 * KIB;
        calls.saturating_add(
            handshake
                + inbound
                + decode
                + write_buffer
                + write_growth
                + encoded_reply
                + assembly_overhead
                + session,
        )
    }

    pub(crate) fn valid(&self) -> bool {
        let w = &self.wire;
        (1..=MESSAGE_BYTES as u32).contains(&w.message_bytes)
            && w.part_bytes > 0
            && w.parts <= PARTS as u32
            && w.request_bytes >= 4
            && w.request_bytes <= 16 << 20
            && w.request_bytes.div_ceil(w.part_bytes) <= w.parts
            && self.calls > 0
            && self.call_bytes >= w.message_bytes.into()
            && self.reservation_bytes() != u64::MAX
    }
}
