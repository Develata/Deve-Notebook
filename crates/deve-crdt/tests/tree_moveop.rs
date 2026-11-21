//! Tests for the move-op tree (W3, `docs/work/1a.md`). Owned by W3.

mod common;

use deve_crdt::tree::MoveTree;

#[test]
#[ignore = "W3: MoveTree is not implemented yet"]
fn paper_fixtures_in_every_delivery_order() {
    common::tree_fixtures::check_tree_fixtures::<MoveTree>(10_000);
}
