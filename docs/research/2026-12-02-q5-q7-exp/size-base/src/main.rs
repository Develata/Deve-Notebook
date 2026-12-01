use ed25519_dalek::{Signer, SigningKey};
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let k = SigningKey::from_bytes(&[7u8; 32]);
    let sig = k.sign(path.as_bytes());
    let v = serde_json::json!({ "sig": sig.to_bytes().to_vec() });
    let l = tokio::net::UnixListener::bind(&path);
    println!("{} {}", v, l.is_ok());
}
