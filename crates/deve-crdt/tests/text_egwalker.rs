//! Tests for the Eg-walker replay (W2, `docs/work/1a.md`). Owned by W2.

mod common;

use deve_crdt::text::EgWalkerText;

#[test]
#[ignore = "W2: EgWalkerText is not implemented yet"]
fn fixtures_in_every_delivery_order() {
    common::text_fixtures::check_text_fixtures::<EgWalkerText>(10_000);
}
