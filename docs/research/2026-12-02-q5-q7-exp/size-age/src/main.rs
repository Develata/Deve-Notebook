use ed25519_dalek::{Signer, SigningKey};
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let k = SigningKey::from_bytes(&[7u8; 32]);
    let sig = k.sign(path.as_bytes());
    let v = serde_json::json!({ "sig": sig.to_bytes().to_vec() });
    let l = tokio::net::UnixListener::bind(&path);
    let pass = age::secrecy::SecretString::from(path.clone());
    let mut r = age::scrypt::Recipient::new(pass.clone());
    r.set_work_factor(10);
    let ct = age::encrypt(&r, b"seed").unwrap();
    let id = age::scrypt::Identity::new(pass);
    let pt = age::decrypt(&id, &ct).unwrap();
    println!("{} {} {}", v, l.is_ok(), pt.len());
}
