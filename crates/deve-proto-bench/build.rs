//! Embed the compiler and profile that built the P2d measurements.

use std::{env, process::Command};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var_os("CARGO_FEATURE_METRICS").is_none() {
        return;
    }
    println!("cargo:rerun-if-env-changed=RUSTC");
    let output = Command::new(env::var_os("RUSTC").expect("Cargo sets RUSTC"))
        .arg("-Vv")
        .output()
        .expect("query the build compiler");
    assert!(
        output.status.success(),
        "build compiler version query failed"
    );
    let compiler = String::from_utf8(output.stdout).expect("UTF-8 compiler version");
    println!(
        "cargo:rustc-env=DEVE_P2D_RUSTC={}",
        compiler.lines().collect::<Vec<_>>().join(" | ")
    );
    println!(
        "cargo:rustc-env=DEVE_P2D_PROFILE={}",
        env::var("PROFILE").expect("Cargo sets PROFILE")
    );
}
