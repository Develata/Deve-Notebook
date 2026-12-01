use ed25519_dalek::{Signer, SigningKey};
use futures_util::SinkExt;
use tokio_tungstenite::tungstenite::Message;
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let k = SigningKey::from_bytes(&[7u8; 32]);
    let sig = k.sign(path.as_bytes());
    let v = serde_json::json!({ "sig": sig.to_bytes().to_vec() });
    let l = tokio::net::UnixListener::bind(&path).unwrap();
    let (s, _) = l.accept().await.unwrap();
    let mut ws = tokio_tungstenite::accept_async(s).await.unwrap();
    ws.send(Message::text(v.to_string())).await.unwrap();
}
