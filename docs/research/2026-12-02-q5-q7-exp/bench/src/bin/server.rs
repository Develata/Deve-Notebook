// Usage: server <socket> <ws|lp> [read_buffer_size]. Echo server over a Unix socket.
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::protocol::WebSocketConfig;

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, mode) = (a[1].clone(), a[2].clone());
    let rbuf: Option<usize> = a.get(3).map(|s| s.parse().unwrap());
    let _ = std::fs::remove_file(&path);
    let l = tokio::net::UnixListener::bind(&path).unwrap();
    eprintln!("ready pid={}", std::process::id());
    loop {
        let (s, _) = l.accept().await.unwrap();
        let mode = mode.clone();
        tokio::spawn(async move {
            if mode == "ws" {
                let mut cfg = WebSocketConfig::default()
                    .max_message_size(Some(2 << 20))
                    .max_frame_size(Some(2 << 20));
                if let Some(r) = rbuf {
                    cfg = cfg.read_buffer_size(r).write_buffer_size(0);
                }
                let mut ws = tokio_tungstenite::accept_async_with_config(s, Some(cfg))
                    .await
                    .unwrap();
                while let Some(Ok(m)) = ws.next().await {
                    if (m.is_text() || m.is_binary()) && ws.send(m).await.is_err() {
                        break;
                    }
                }
            } else {
                let (mut r, mut w) = s.into_split();
                loop {
                    let mut len = [0u8; 4];
                    if r.read_exact(&mut len).await.is_err() {
                        break;
                    }
                    let n = u32::from_be_bytes(len) as usize;
                    if n > 2 << 20 {
                        break;
                    }
                    let mut buf = vec![0u8; n];
                    if r.read_exact(&mut buf).await.is_err() {
                        break;
                    }
                    w.write_all(&len).await.unwrap();
                    w.write_all(&buf).await.unwrap();
                }
            }
        });
    }
}
