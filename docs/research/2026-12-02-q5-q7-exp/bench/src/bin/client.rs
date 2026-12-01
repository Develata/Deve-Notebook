// Usage: client <socket> <ws|lp> idle <n> <secs>  |  client <socket> <ws|lp> rtt <count> <bytes>
use futures_util::{SinkExt, StreamExt};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_tungstenite::tungstenite::Message;

type Ws = tokio_tungstenite::WebSocketStream<tokio::net::UnixStream>;

async fn ws_connect(path: &str) -> Ws {
    let s = tokio::net::UnixStream::connect(path).await.unwrap();
    let (ws, _) = tokio_tungstenite::client_async("ws://localhost/v1", s)
        .await
        .unwrap();
    ws
}

#[tokio::main(flavor = "current_thread")]
async fn main() {
    let a: Vec<String> = std::env::args().collect();
    let (path, mode, cmd) = (a[1].as_str(), a[2].as_str(), a[3].as_str());
    if cmd == "idle" {
        let n: usize = a[4].parse().unwrap();
        let secs: u64 = a[5].parse().unwrap();
        let mut held_ws = Vec::new();
        let mut held_lp = Vec::new();
        for _ in 0..n {
            if mode == "ws" {
                let mut ws = ws_connect(path).await;
                ws.send(Message::text("{\"hello\":1}")).await.unwrap();
                ws.next().await.unwrap().unwrap();
                held_ws.push(ws);
            } else {
                let mut s = tokio::net::UnixStream::connect(path).await.unwrap();
                let body = b"{\"hello\":1}";
                s.write_all(&(body.len() as u32).to_be_bytes())
                    .await
                    .unwrap();
                s.write_all(body).await.unwrap();
                let mut buf = vec![0u8; 4 + body.len()];
                s.read_exact(&mut buf).await.unwrap();
                held_lp.push(s);
            }
        }
        eprintln!("holding {n}");
        tokio::time::sleep(std::time::Duration::from_secs(secs)).await;
        return;
    }
    let count: usize = a[4].parse().unwrap();
    let bytes: usize = a[5].parse().unwrap();
    let payload = "x".repeat(bytes);
    let mut lat = Vec::with_capacity(count);
    if mode == "ws" {
        let mut ws = ws_connect(path).await;
        for _ in 0..count {
            let t = std::time::Instant::now();
            ws.send(Message::text(payload.clone())).await.unwrap();
            let m = ws.next().await.unwrap().unwrap();
            assert_eq!(m.len(), bytes);
            lat.push(t.elapsed().as_nanos() as u64);
        }
    } else {
        let mut s = tokio::net::UnixStream::connect(path).await.unwrap();
        let mut buf = vec![0u8; bytes];
        for _ in 0..count {
            let t = std::time::Instant::now();
            s.write_all(&(bytes as u32).to_be_bytes()).await.unwrap();
            s.write_all(payload.as_bytes()).await.unwrap();
            let mut len = [0u8; 4];
            s.read_exact(&mut len).await.unwrap();
            s.read_exact(&mut buf).await.unwrap();
            lat.push(t.elapsed().as_nanos() as u64);
        }
    }
    lat.sort_unstable();
    let p = |q: f64| lat[((lat.len() as f64 - 1.0) * q) as usize] as f64 / 1e3;
    println!(
        "{mode} bytes={bytes} n={count} p50_us={:.1} p99_us={:.1} max_us={:.1}",
        p(0.5),
        p(0.99),
        p(1.0)
    );
}
