// A largest-size op frame (1,048,644 bytes): a JSON envelope with base64,
// versus a binary message (a length-prefixed JSON header, then raw bytes).
use base64::Engine;
use serde::{Deserialize, Serialize};

#[derive(Serialize, Deserialize)]
struct Env {
    kind: String,
    request_id: String,
    frame: String,
}

fn main() {
    let frame: Vec<u8> = (0..1_048_644u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let b64 = base64::engine::general_purpose::STANDARD;
    let iters = 50;
    let t = std::time::Instant::now();
    let mut total = 0usize;
    for _ in 0..iters {
        let e = Env {
            kind: "submit".into(),
            request_id: "00112233445566778899aabbccddeeff".into(),
            frame: b64.encode(&frame),
        };
        let s = serde_json::to_string(&e).unwrap();
        total += s.len();
        let d: Env = serde_json::from_str(&s).unwrap();
        let back = b64.decode(d.frame).unwrap();
        assert_eq!(back.len(), frame.len());
    }
    let json_ms = t.elapsed().as_secs_f64() * 1e3 / iters as f64;
    let t = std::time::Instant::now();
    for _ in 0..iters {
        let hdr = serde_json::to_vec(&serde_json::json!({
            "kind": "submit",
            "request_id": "00112233445566778899aabbccddeeff",
            "len": frame.len()
        }))
        .unwrap();
        let mut msg = Vec::with_capacity(4 + hdr.len() + frame.len());
        msg.extend_from_slice(&(hdr.len() as u32).to_be_bytes());
        msg.extend_from_slice(&hdr);
        msg.extend_from_slice(&frame);
        let hl = u32::from_be_bytes(msg[..4].try_into().unwrap()) as usize;
        let _h: serde_json::Value = serde_json::from_slice(&msg[4..4 + hl]).unwrap();
        let body = msg[4 + hl..].to_vec();
        assert_eq!(body.len(), frame.len());
    }
    let bin_ms = t.elapsed().as_secs_f64() * 1e3 / iters as f64;
    println!(
        "json_b64 bytes={} ms_per_roundtrip={json_ms:.2}; binary bytes~{} ms_per_roundtrip={bin_ms:.2}",
        total / iters,
        frame.len() + 80
    );
}
