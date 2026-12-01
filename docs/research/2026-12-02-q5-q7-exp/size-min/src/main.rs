use chacha20poly1305::{ChaCha20Poly1305, aead::{Aead, KeyInit}};
use ed25519_dalek::{Signer, SigningKey};
use hmac::Mac;
#[tokio::main(flavor = "current_thread")]
async fn main() {
    let path = std::env::args().nth(1).unwrap_or_default();
    let k = SigningKey::from_bytes(&[7u8; 32]);
    let sig = k.sign(path.as_bytes());
    let v = serde_json::json!({ "sig": sig.to_bytes().to_vec() });
    let l = tokio::net::UnixListener::bind(&path);
    let params = scrypt::Params::new(10, 8, 1, 32).unwrap();
    let mut key = [0u8; 32];
    scrypt::scrypt(path.as_bytes(), b"salt", &params, &mut key).unwrap();
    let hk = hkdf::Hkdf::<sha2::Sha256>::new(Some(b"s"), &key);
    let mut okm = [0u8; 32];
    hk.expand(b"i", &mut okm).unwrap();
    let mut m = <hmac::Hmac<sha2::Sha256> as Mac>::new_from_slice(&okm).unwrap();
    m.update(b"h");
    let tag = m.finalize().into_bytes();
    let c = ChaCha20Poly1305::new((&okm).into());
    let ct = c.encrypt((&[0u8; 12]).into(), b"seed".as_ref()).unwrap();
    let pt = c.decrypt((&[0u8; 12]).into(), ct.as_ref()).unwrap();
    println!("{} {} {} {}", v, l.is_ok(), tag.len(), pt.len());
}
