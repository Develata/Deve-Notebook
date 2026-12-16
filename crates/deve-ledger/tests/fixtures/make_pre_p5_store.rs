//! Run as tests/make_pre_p5_store.rs in the archived baseline. See README.md.
#![cfg(all(feature = "store", feature = "testkit"))]

#[allow(dead_code)]
mod common;
mod harness;
mod support;

use deve_ledger::store::{Options, Store};
use deve_ledger::{Response, State};
use std::{env, fs, io, path::PathBuf};

fn fixture_entropy(bytes: &mut [u8]) -> io::Result<()> {
    bytes.fill(0x29);
    Ok(())
}

#[test]
fn make_pre_p5_store() {
    let dir = PathBuf::from(env::var_os("P5_FIXTURE_OUTPUT").unwrap());
    fs::create_dir(&dir).unwrap();
    let options = Options {
        entropy: fixture_entropy,
        ..Options::default()
    };
    let no_time = || None;
    let mut store = Store::create(
        &dir,
        &harness::descriptor(),
        support::repo("R1"),
        options,
        &no_time,
    )
    .unwrap();
    let world = support::World::build();
    for name in ["g1", "c0", "t0"] {
        let frame = harness::frame(world.get(name));
        assert_eq!(
            store.deliver(&frame, &no_time).unwrap(),
            Response::New(State::Admitted)
        );
    }
    assert_eq!(
        store.text(&harness::node(&world, "c0")).unwrap().as_deref(),
        Some("ab")
    );
    store.close().unwrap();
}
