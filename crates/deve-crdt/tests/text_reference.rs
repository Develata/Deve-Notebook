//! Tests for the FugueMax reference interpreter (W1, `docs/work/1a.md`).
//! Owned by W1.

mod common;

use deve_crdt::text::ReferenceText;

#[test]
#[ignore = "W1: ReferenceText is not implemented yet"]
fn fixtures_in_every_delivery_order() {
    common::text_fixtures::check_text_fixtures::<ReferenceText>(10_000);
}
