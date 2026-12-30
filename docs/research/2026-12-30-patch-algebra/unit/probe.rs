#![forbid(unsafe_code)]
mod baseline;
mod cuts;
#[allow(dead_code, reason = "Shared fixtures for several engine observations")]
#[path = "../refactor/fixture.rs"]
mod fixture;
mod project;
mod restart;
#[path = "../continuation/signed.rs"]
mod signed;
mod store;
mod story;
mod wire;
use deve_ledger::op_id;
use std::{env, fs};

fn main() {
    let mode = env::args().nth(1).unwrap();
    if mode == "exercise" {
        let bytes = baseline::run();
        let context = op_id(&bytes).0;
        println!("public dictionary {} bytes", bytes.len());
        fs::write("base", bytes).unwrap();
        story::run(context);
        return;
    }
    let context = op_id(&fs::read("base").unwrap()).0;
    restart::run(&mode, context);
}
