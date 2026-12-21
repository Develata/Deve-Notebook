use super::{HTTP, counting::LIVE, masked};
use deve_model::wire::MESSAGE_BYTES as M;
use deve_protocol::{limits::HostLimits, transport};
use futures_util::StreamExt;
use std::sync::atomic::Ordering::Relaxed;
use tokio::io::{self, AsyncReadExt};
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};

pub fn full(mut text: String) -> Vec<u8> {
    text.extend(std::iter::repeat_n(' ', M - text.len()));
    masked(129, text.as_bytes())
}
pub fn stream(data: &[u8]) -> impl io::AsyncRead + io::AsyncWrite + Unpin + '_ {
    // A separate read for HTTP, exactly as after a successful upgrade.
    io::join(HTTP.as_bytes().chain(data), io::sink())
}

// Drop each whole frame before measuring exactly the same read allocation
// the driver should retain. Source bytes are already live in both runs.
pub async fn codec<const N: usize>(limits: &HostLimits, data: &[u8]) -> [usize; N] {
    let base = LIVE.load(Relaxed);
    let mut ws = WebSocketStream::from_raw_socket(
        tokio::io::join(data, tokio::io::sink()),
        Role::Server,
        Some(transport::config(limits)),
    )
    .await;
    let mut samples = [0; N];
    for sample in &mut samples {
        assert_eq!(ws.next().await.unwrap().unwrap().len(), M);
        *sample = LIVE.load(Relaxed) - base;
    }
    samples
}

// The packed names, doubled scratch and decoded key together request
// nearly four message lengths. Allow 1 KiB for the envelope and short keys.
pub const DUPLICATE_MIN: usize = 4 * M - 1024;

pub fn duplicate_names() -> Vec<u8> {
    // Five members, trailing escape: one of json_memory_bounds' joint peaks.
    let tail = r#","":0"#.repeat(4);
    let name = "a".repeat(M - tail.len() - r#"{"\n":0}"#.len());
    let mut frames = full(format!(r#"{{"{name}\n":0{tail}}}"#));
    // InvalidRequest is recoverable. End the stream with a peer Close.
    frames.extend(masked(136, &[]));
    frames
}
