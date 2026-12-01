// Usage: scrypt_mem <logN>. age's parameters: r = 8, p = 1.
fn main() {
    let log_n: u8 = std::env::args().nth(1).unwrap().parse().unwrap();
    let params = scrypt::Params::new(log_n, 8, 1, 32).unwrap();
    let mut key = [0u8; 32];
    let t = std::time::Instant::now();
    scrypt::scrypt(b"correct horse", b"0123456789abcdef", &params, &mut key).unwrap();
    println!(
        "logN={log_n} ms={:.0} key0={}",
        t.elapsed().as_secs_f64() * 1e3,
        key[0]
    );
}
