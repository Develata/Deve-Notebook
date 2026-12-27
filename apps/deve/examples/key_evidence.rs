//! P4 key-file interoperability and unlock measurements.

#[cfg(unix)]
fn main() -> Result<(), Box<dyn std::error::Error>> {
    use std::path::Path;

    use deve_app::root_file::{self, Passphrase, UnlockOptions};

    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let passphrase =
        Passphrase::from(include_str!("../tests/fixtures/go-logn18.passphrase").trim_end());
    let payload = include_bytes!("../tests/fixtures/root-payload-v1.bin");
    match args.as_slice() {
        [command, path] if command == "seal17" => {
            root_file::seal(Path::new(path), payload, passphrase)?;
            println!("sealed R1 at logN 17");
        }
        [command, path] if command == "open17" || command == "open18" => {
            let options = if command == "open18" {
                UnlockOptions::ALLOW_LOG_N_18
            } else {
                UnlockOptions::STANDARD
            };
            let bytes = root_file::open(Path::new(path), passphrase, options)?;
            if bytes.as_slice() != payload {
                return Err("unlock did not recover the fixture payload".into());
            }
            println!("unlocked and verified the R1 payload");
        }
        _ => return Err("expected seal17 FILE, open17 FILE, or open18 FILE".into()),
    }
    Ok(())
}

#[cfg(not(unix))]
fn main() {
    eprintln!("key-file measurements require Unix");
    std::process::exit(1);
}
