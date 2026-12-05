//! E: admissions, counters and the retained delivery history.

use super::rules::{chain, committed, prepared, rejected};
use super::*;
use crate::harness::frame;
use crate::support::World;

#[test]
fn one_number_for_multiple_admissions_and_a_wake() {
    let world = World::build();
    let mut check = Check::new();
    prepared(&mut check, &world);
    let (p, _) = chain(&world);
    let [x, m] = ["t0", "m1"].map(|id| frame(world.get(id)));
    let p_frame = frame(&p);
    let no_commit = check.store().table_rows("counters").unwrap();
    let p_key = request_key(0, 1);
    assert_eq!(
        check.settle(p_key, &[&p_frame]),
        Settlement::Waiting {
            missing: vec![world.id("t0")]
        }
    );
    rejected(
        check.settle(request_key(0, 2), &[&x, &[0]]),
        "Malformed{framing}",
        1,
        None,
    );
    check.batch(&[&p_frame], Some(100));
    assert_eq!(check.store().table_rows("counters").unwrap(), no_commit);
    let answer = committed(check.settle_at(request_key(0, 3), repo("R1"), &[&x, &m], Some(200)));
    assert_eq!(
        answer.inline_ops.iter().map(|op| op.id).collect::<Vec<_>>(),
        [world.id("t0"), world.id("m1")]
    );
    let counters = check.store().table_rows("counters").unwrap();
    committed(check.settle(p_key, &[&p_frame]));
    committed(check.settle(request_key(0, 4), &[&x, &m]));
    assert_eq!(check.store().table_rows("counters").unwrap(), counters);
}

#[test]
fn abbreviated_row_fingerprints_every_admission() {
    let world = World::build();
    // A singleton root grant fits. The next row with a tree, two text ops
    // and their heads exceeds this budget and evicts the first row.
    let mut check = Check::with_options(Limits::default(), 90);
    let [g, c, x] = ["g1", "c0", "t0"].map(|id| frame(world.get(id)));
    let (p, _) = chain(&world);
    check.batch(&[&g], None);
    check.batch(&[&frame(&p)], Some(100));
    committed(check.settle_at(request_key(0, 1), repo("R1"), &[&c, &x], Some(200)));
    let rows = check.store().table_rows("delivery").unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(&rows[0].1[..2], &[1, 2]);
    assert_eq!(
        &rows[0].1[34..],
        &[&[1][..], &200u64.to_be_bytes()].concat()
    );
    assert_eq!(check.store().test_retained_delivery_bytes().unwrap(), 43);
}
