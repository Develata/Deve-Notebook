//! Count codec storage only. All encoded replies exist before the baseline.
#![allow(unsafe_code)]
#[path = "support/counting.rs"]
mod counting;
use counting::{LIVE, PEAK};
use deve_protocol::{limits::HostLimits, transport::config};
use futures_util::{FutureExt, SinkExt};
use std::sync::atomic::Ordering::Relaxed;
use tokio_tungstenite::{
    WebSocketStream,
    tungstenite::{Message, protocol::Role},
};

#[test]
fn write_storage() {
    let limits = HostLimits::default();
    let max = limits.wire.message_bytes as usize;
    for first in [32, max, max - 1] {
        let mut ws = WebSocketStream::from_raw_socket(
            tokio::io::join(tokio::io::empty(), tokio::io::sink()),
            Role::Server,
            Some(config(&limits)),
        )
        .now_or_never()
        .unwrap();
        let large = Message::text("x".repeat(max));
        let warm = Message::text("x".repeat(first));
        let start = LIVE.load(Relaxed);
        let mut samples = [(0, 0); 4];
        for (i, slot) in samples.iter_mut().enumerate() {
            PEAK.store(LIVE.load(Relaxed), Relaxed);
            ws.send(if i == 0 { warm.clone() } else { large.clone() })
                .now_or_never()
                .unwrap()
                .unwrap();
            *slot = (PEAK.load(Relaxed) - start, LIVE.load(Relaxed) - start);
            assert!(slot.0 as u64 <= limits.write_buffer_bytes() + limits.write_growth_bytes());
            assert!(slot.1 as u64 <= limits.write_growth_bytes());
        }
        assert_eq!(samples[2].1, samples[1].1);
        assert_eq!(samples[3].1, samples[1].1);
        eprintln!("first={first} (peak, retained)={samples:?}");
    }
}
