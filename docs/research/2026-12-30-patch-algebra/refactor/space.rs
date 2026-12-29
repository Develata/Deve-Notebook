//! Isolate the allocation shape of the two adapters. No storage, indexes,
//! transaction, allocation by the predicate, or page cache in these numbers.
use crate::{allocations, screen::Plan};
use deve_model::{Frontier, OpId};
use std::{convert::Infallible, hint::black_box};

fn names(n: usize, first: u64) -> Vec<[u8; 32]> {
    // Same growth as pushing the suffixes of a sorted range one at a time.
    let mut rows = Vec::new();
    for i in 0..n {
        rows.push(OpId::from_u64(first + 2 * i as u64).0);
    }
    rows
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Usage {
    bytes: usize,
    calls: usize,
}

fn measure(make: impl FnOnce() -> Frontier, expected: &Frontier) -> Usage {
    let before = allocations::snapshot();
    allocations::start_peak();
    let actual = black_box(make());
    let after = allocations::snapshot();
    assert_eq!(actual, *expected);
    drop(actual);
    assert_eq!(allocations::snapshot().live, before.live);
    Usage {
        bytes: after.peak - before.live,
        calls: after.allocations - before.allocations,
    }
}

#[derive(Clone, Copy, Debug)]
enum Hit {
    Never,
    Alternate,
    Always,
}

#[derive(Clone, Copy, Debug)]
struct Case(usize, usize, Hit);
impl Case {
    fn compare(self) -> [Usage; 2] {
        let Case(a, b, hit) = self;
        let own: Frontier = names(a, 1).into_iter().map(OpId).collect();
        let main: Frontier = names(b, 2).into_iter().map(OpId).collect();
        let hides = |m: OpId| match hit {
            Hit::Never => false,
            Hit::Alternate => m.0[31] & 2 != 0,
            Hit::Always => true,
        };
        let expected = own
            .iter()
            .chain(main.iter().filter(|&&m| a == 0 || !hides(m)))
            .copied()
            .collect();
        let covers = |_, m| Ok::<_, Infallible>(hides(m));
        let plans = [Plan::KeepCollectors, Plan::OneBuffer];
        let delivery = plans.map(|p| measure(|| p.sets(&own, &main, covers).unwrap(), &expected));
        assert_eq!(delivery[0], delivery[1], "{self:?}");
        plans.map(|p| {
            measure(
                || p.rows(names(a, 1), || Ok(names(b, 2)), covers).unwrap(),
                &expected,
            )
        })
    }
}

#[test]
fn collector_space() {
    use Hit::*;
    let widths = [
        0, 1, 2, 4, 7, 8, 9, 11, 12, 16, 17, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256, 257,
    ];
    let mut totals = [0usize; 3];
    let mut worst = None;
    let mut best = None;
    let mut compare = |case: Case| {
        let [old, new] = case.compare();
        let delta = new.bytes as isize - old.bytes as isize;
        totals[(delta.signum() + 1) as usize] += 1;
        let observation = (delta, case, old, new);
        if worst.is_none_or(|(d, _, _, _)| delta > d) {
            worst = Some(observation);
        }
        if best.is_none_or(|(d, _, _, _)| delta < d) {
            best = Some(observation);
        }
    };
    for a in widths {
        for b in widths {
            for hit in [Never, Alternate, Always] {
                compare(Case(a, b, hit));
            }
        }
    }
    println!("raw peak (less, equal, more)={totals:?} best={best:?} worst={worst:?}");
    for case in [
        Case(0, 4096, Never),
        Case(1, 4095, Never),
        Case(1, 4096, Never),
        Case(1, 4097, Never),
        Case(4096, 1, Never),
        Case(4096, 0, Never),
        Case(64, 64, Never),
        Case(64, 64, Always),
        Case(1024, 1024, Alternate),
        Case(4096, 4096, Always),
    ] {
        let [a, b] = case.compare();
        println!(
            "{case:?} calls={}/{} bytes={}/{}",
            a.calls, b.calls, a.bytes, b.bytes
        );
    }
    // Count the two layouts of a buffer crossing 4096 IDs. Collect only
    // those requests in a new scope, so these bytes are not added to Usage.
    let sizes = [4096, 8192].map(|n| std::alloc::Layout::array::<OpId>(n).unwrap());
    for b in 4095..=4097 {
        for plan in [Plan::KeepCollectors, Plan::OneBuffer] {
            let (_, only) = allocations::with_layouts(sizes, || {
                let result = plan
                    .rows(
                        names(1, 1),
                        || Ok(names(b, 2)),
                        |_, _| Ok::<_, Infallible>(false),
                    )
                    .unwrap();
                assert_eq!(result.len(), b + 1);
            });
            assert_eq!(only.live, 0);
            println!(
                "layouts b={b} {plan:?} calls={} peak={}",
                only.allocations, only.peak
            );
        }
    }
}
