//! Keep the catalogues out of the runtime dependency tree.
mod generator;

use std::{env, fs, path::PathBuf};

fn catalogue(path: &str) -> String {
    println!("cargo::rerun-if-changed={path}");
    fs::read_to_string(path).unwrap_or_else(|error| panic!("{path}: {error}"))
}

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rerun-if-changed=generator.rs");
    let source = catalogue(generator::EN);
    let translation = catalogue(generator::ZH);
    let code = generator::generate(&source, &translation).unwrap_or_else(|error| panic!("{error}"));
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    fs::write(out.join("messages.rs"), code).unwrap();
}
