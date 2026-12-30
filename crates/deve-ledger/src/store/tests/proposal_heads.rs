//! Exhaust the small coverage tables independently of the reachability index.
use crate::store::{StoreError, command_cut::proposal_heads};
use deve_model::{Frontier, OpId};
use std::collections::BTreeSet;

#[test]
fn first_cover_and_first_error_bound_the_search() {
    // Separate ranges in both orders, then both interleavings.
    for (p, m, step) in [(1, 11, 1), (11, 1, 1), (1, 2, 2), (2, 1, 2)] {
        let ids = |start: u64| {
            (0_u64..3)
                .map(|i| OpId::from_u64(start + i * step))
                .collect::<Vec<_>>()
        };
        let (own, main) = (ids(p), ids(m));
        for a in 0..=3 {
            for b in 0..=3 {
                for mask in 0..1_u16 << (a * b) {
                    check::<Vec<_>>(&own[..a], &main[..b], mask);
                    check::<BTreeSet<_>>(&own[..a], &main[..b], mask);
                }
            }
        }
    }
}

fn check<H>(own: &[OpId], main: &[OpId], mask: u16)
where
    H: FromIterator<OpId> + Extend<OpId> + IntoIterator<Item = OpId>,
{
    let mut trace = Vec::new();
    let mut expected = own.to_vec();
    for (j, &m) in main.iter().enumerate() {
        let first = (0..own.len()).find(|i| mask & (1 << (j * own.len() + i)) != 0);
        if first.is_none() {
            expected.push(m);
        }
        let count = first.map_or(own.len(), |i| i + 1);
        for (i, &p) in own[..count].iter().enumerate() {
            trace.push(((p, m), Some(i) == first));
        }
    }
    // The last iteration lets all probes succeed.
    for fail in 0..=trace.len() {
        let mut calls = 0;
        let result = proposal_heads::<H, _, _>(
            || own.iter().copied(),
            || Ok(main.iter().copied()),
            |p, m| {
                let (pair, covered) = trace[calls];
                assert_eq!((p, m), pair);
                calls += 1;
                if calls == fail + 1 {
                    Err(StoreError::StoreCorrupt("probe"))
                } else {
                    Ok(covered)
                }
            },
        );
        if fail == trace.len() {
            assert_eq!(calls, fail);
            assert_eq!(
                result.unwrap(),
                expected.iter().copied().collect::<Frontier>()
            );
        } else {
            assert_eq!(calls, fail + 1);
            assert!(matches!(result, Err(StoreError::StoreCorrupt("probe"))));
        }
    }
}

#[test]
fn failed_main_read_returns_no_heads_and_makes_no_probes() {
    let result = proposal_heads::<Vec<_>, _, std::iter::Empty<OpId>>(
        || std::iter::once(OpId::from_u64(1)),
        || Err(StoreError::StoreCorrupt("main heads")),
        |_, _| panic!("no MAIN heads"),
    );
    assert!(matches!(
        result,
        Err(StoreError::StoreCorrupt("main heads"))
    ));
}
