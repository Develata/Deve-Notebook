//! Operation counts and allocation deltas on actual v1 reads. Only disposable
//! test stores created by the study are used for missing-index experiments.
use crate::{
    allocations,
    fixture::*,
    screen::{ADAPTERS, Adapter},
};
use deve_core::Engine;
use deve_ledger::store::{Reader, StoreError, with_hook_counts};
use deve_model::{Frontier, OpId, Target};

use Edge::*;

struct Fan {
    target: Target,
    proposals: Frontier,
    main: Frontier,
}

fn populate(e: &mut Engine, a: usize, b: usize, link: Edge) -> Fan {
    let doc = new_document(e);
    let creation = OpId(doc.0);
    let mut seed = e
        .test_reader()
        .at_cut(|cut| cut.op(creation))
        .unwrap()
        .unwrap();
    seed.target = Target::Doc(doc);
    let mut frames: Vec<_> = (0..b)
        .map(|j| {
            insertion(
                &seed,
                MAIN,
                200 + j as u64,
                '甲',
                Frontier::root(),
                [creation].into(),
            )
        })
        .collect();
    let main: Frontier = frames.iter().map(|frame| id(frame)).collect();
    for i in 0..a {
        let (parents, auth) = match link {
            Absent => (Frontier::root(), [creation].into()),
            Evidence => (Frontier::root(), main.clone()),
            Parent => (main.clone(), Frontier::root()),
        };
        frames.push(insertion(
            &seed,
            PROPOSAL,
            400.max(200 + b as u64) + i as u64,
            '乙',
            parents,
            auth,
        ));
    }
    let proposals = frames[b..].iter().map(|frame| id(frame)).collect();
    for chunk in frames.chunks(256) {
        receive(e, chunk, chunk.len(), false);
    }
    Fan {
        target: seed.target,
        proposals,
        main,
    }
}

fn sample<T>(probes: usize, mut read: impl FnMut() -> T) -> (usize, usize, u64) {
    drop(read());
    let mut low = usize::MAX;
    let mut high = 0;
    let mut nodes = None;
    for _ in 0..5 {
        let (peak, counts) = with_hook_counts(|| {
            let before = allocations::start_peak();
            let result = read();
            let bytes = allocations::snapshot().peak.checked_sub(before).unwrap();
            drop(result);
            bytes
        });
        assert_eq!(counts.reach_rows, 2 * probes as u64);
        assert_eq!(counts.read_bodies, 0);
        assert_eq!(*nodes.get_or_insert(counts.reach_nodes), counts.reach_nodes);
        low = low.min(peak);
        high = high.max(peak);
    }
    (low, high, nodes.unwrap())
}

#[test]
fn width_and_repeated_slots() {
    for (a, b, link) in [
        (0, 0, Absent),
        (0, 8, Absent),
        (8, 0, Absent),
        (1, 1, Absent),
        (8, 8, Absent),
        (32, 32, Absent),
        (64, 64, Absent),
        (64, 64, Evidence),
        (64, 64, Parent),
    ] {
        let mut e = open(&format!("fan-{a}-{b}-{link:?}"), true);
        let fan = populate(&mut e, a, b, link);
        let target = fan.target;
        let expected: Frontier = fan
            .proposals
            .iter()
            .chain(fan.main.iter().filter(|_| link != Parent))
            .copied()
            .collect();
        let probes = if link == Parent { b } else { a * b };
        let reader = e.test_reader();
        let direct = || reader.at_cut(|cut| cut.heads(target, PROPOSAL)).unwrap();
        assert_eq!(direct(), expected);
        let (lo, hi, nodes) = sample(probes, direct);
        println!("{a}x{b} {link:?} probes={probes} nodes={nodes} cut={lo}..{hi}");
        for n in [1, 5] {
            let groups = vec![(target, PROPOSAL); n];
            let delivery = || reader.delivery_tip_heads(&groups).unwrap();
            let (low, high, actual) = sample(probes, delivery);
            assert_eq!(actual, nodes);
            let heads = delivery();
            assert_eq!(heads.heads(), vec![expected.clone(); n]);
            let bound = heads.heap_bytes();
            let live = allocations::snapshot().live;
            drop(heads);
            let held = live.wrapping_sub(allocations::snapshot().live);
            assert!(held <= bound);
            println!("   {n} slots peak={low}..{high} held={held} charge={bound}");
        }
        for adapter in ADAPTERS {
            let (heads, counts) =
                with_hook_counts(|| adapter.read(&reader, &fan.proposals, &fan.main));
            assert_eq!(heads.unwrap(), expected);
            assert_eq!(
                (counts.reach_rows, counts.reach_nodes, counts.read_bodies),
                (2 * probes as u64, nodes, 0)
            );
        }
        drop(reader);
        e.close().unwrap();
    }
}

// Replay the allocator counterexample with real signed heads. The study
// adapters receive the raw names from the fixture, not from the product DB.
#[test]
#[ignore = "4097 signed heads, run with check.py --release"]
fn signed_width_boundary() {
    let mut e = open("signed-width", true);
    let fan = populate(&mut e, 1, 4096, Absent);
    let rd = e.test_reader();
    let expected: Frontier = fan
        .proposals
        .iter()
        .chain(fan.main.iter())
        .copied()
        .collect();
    assert_eq!(expected.len(), 4097);
    for route in [Route::Cut, Route::Delivery]
        .into_iter()
        .chain(ADAPTERS.map(Route::Study))
    {
        let read = || query(&rd, &fan, route).unwrap();
        assert_eq!(read(), expected);
        let (lo, hi, nodes) = sample(4096, read);
        assert_eq!(nodes, 0);
        println!("signed 1x4096 {route:?} peak={lo}..{hi}");
    }
    drop(rd);
    e.close().unwrap();
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Cut,
    Delivery,
    Study(Adapter),
}

fn query(reader: &Reader, fan: &Fan, route: Route) -> Result<Frontier, StoreError> {
    let target = fan.target;
    match route {
        Route::Study(adapter) => adapter.read(reader, &fan.proposals, &fan.main),
        Route::Cut => reader.at_cut(|cut| cut.heads(target, PROPOSAL)),
        Route::Delivery => {
            let state = reader.delivery_tip_heads(&[(target, MAIN), (target, PROPOSAL)])?;
            Ok(state.heads()[1].clone())
        }
    }
}

#[test]
fn missing_replay_row_stops_at_the_first_failed_probe() {
    for route in [Route::Cut, Route::Delivery]
        .into_iter()
        .chain(ADAPTERS.map(Route::Study))
    {
        for proposals in [true, false] {
            for i in 0..3 {
                let mut e = open(&format!("missing-{route:?}-{proposals}-{i}"), true);
                let fan = populate(&mut e, 3, 3, Absent);
                let ids = if proposals { &fan.proposals } else { &fan.main };
                let missing = *ids.iter().nth(i).unwrap();
                e.test_store().test_remove_replay_row(missing).unwrap();
                let rd = e.test_reader();
                let read = || query(&rd, &fan, route);
                let (result, counts) = with_hook_counts(read);
                assert!(
                    matches!(result, Err(StoreError::StoreCorrupt("reach_R_op"))),
                    "{result:?}"
                );
                // Each probe reads the MAIN row first and the proposal row second.
                assert_eq!(
                    counts.reach_rows,
                    (if proposals { 2 * i + 2 } else { 6 * i + 1 }) as u64
                );
                assert!(matches!(read(), Err(StoreError::StoreStopped)));
                drop(rd);
                e.close().unwrap();
            }
        }
        // As soon as the first proposal covers MAIN, subsequent candidates for
        // that MAIN head are never queried, even if their R rows are missing.
        let mut e = open(&format!("short-{route:?}"), true);
        let fan = populate(&mut e, 3, 1, Parent);
        let last = *fan.proposals.iter().last().unwrap();
        e.test_store().test_remove_replay_row(last).unwrap();
        let rd = e.test_reader();
        let (result, counts) = with_hook_counts(|| query(&rd, &fan, route));
        assert_eq!(result.unwrap(), fan.proposals);
        assert_eq!(counts.reach_rows, 2);
        drop(rd);
        e.close().unwrap();
    }
}
