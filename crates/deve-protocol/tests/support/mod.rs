pub use deve_model::wire::MESSAGE_BYTES as MAX;
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

pub fn config(read: usize) -> WebSocketConfig {
    deve_protocol::transport::config(&deve_protocol::limits::HostLimits {
        read_buffer_bytes: read,
        ..Default::default()
    })
}

// A masked client text frame or continuation with a fixed test mask.
pub fn frame(out: &mut Vec<u8>, first: bool, last: bool, n: usize) {
    out.push((u8::from(last) << 7) | u8::from(first));
    match n {
        0..=125 => out.push(128 | n as u8),
        126..=65535 => {
            out.push(254);
            out.extend((n as u16).to_be_bytes());
        }
        _ => {
            out.push(255);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend([7; 4]);
    out.resize(out.len() + n, b'x' ^ 7);
}
