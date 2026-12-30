//! Operation counts and allocation deltas on actual v1 reads. Only disposable
//! test stores created by the study are used for missing-index experiments.
use crate::{
    allocations,
    fixture::*,
    screen::{ADAPTERS, Adapter, Plan, suffixes},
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
        (0, 8, Parent),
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
        let all_covered = a > 0 && link == Parent;
        let expected: Frontier = fan
            .proposals
            .iter()
            .chain(fan.main.iter().filter(|_| !all_covered))
            .copied()
            .collect();
        let probes = if all_covered { b } else { a * b };
        assert_eq!(
            crate::command::heads(&mut e, target, PROPOSAL, probes).unwrap(),
            expected
        );
        assert_eq!(
            crate::command::heads(&mut e, target, MAIN, 0).unwrap(),
            fan.main
        );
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

// Compare the old exact-size construction against the actual range-growth
// policy. This control uses the same two study plans and public R query.
fn exact(heads: &Frontier) -> Vec<[u8; 32]> {
    heads.iter().map(|id| id.0).collect()
}

#[test]
#[ignore = "signed width boundaries, run with check.py --release"]
fn signed_width_boundary() {
    for b in [4095, 4096, 4097] {
        let mut e = open(&format!("signed-{b}"), true);
        let fan = populate(&mut e, 1, b, Absent);
        let rd = e.test_reader();
        let expected: Frontier = fan
            .proposals
            .iter()
            .chain(fan.main.iter())
            .copied()
            .collect();
        assert_eq!(expected.len(), b + 1);
        println!(
            "b={b} exact={} push={}",
            exact(&fan.main).capacity(),
            suffixes(&fan.main).capacity()
        );
        assert_eq!(
            crate::command::heads(&mut e, fan.target, PROPOSAL, b).unwrap(),
            expected
        );
        for route in [Route::Cut, Route::Delivery]
            .into_iter()
            .chain(ADAPTERS.map(Route::Study))
        {
            let mut read = || query(&mut e, &rd, &fan, route, b).unwrap();
            assert_eq!(read(), expected);
            let (lo, hi, nodes) = sample(b, read);
            assert_eq!(nodes, 0);
            println!("signed 1x{b} {route:?} peak={lo}..{hi}");
        }
        for plan in [Plan::KeepCollectors, Plan::OneBuffer] {
            let control = || {
                rd.at_cut(|cut| {
                    plan.rows(
                        exact(&fan.proposals),
                        || Ok(exact(&fan.main)),
                        |q, m| {
                            cut.covers_r(q, m)?
                                .ok_or(StoreError::StoreCorrupt("missing study head"))
                        },
                    )
                })
                .unwrap()
            };
            assert_eq!(control(), expected);
            let (lo, hi, nodes) = sample(b, control);
            assert_eq!(nodes, 0);
            println!("signed 1x{b} Exact({plan:?}) peak={lo}..{hi}");
        }
        drop(rd);
        e.close().unwrap();
    }
}

#[derive(Clone, Copy, Debug)]
enum Route {
    Command,
    Cut,
    Delivery,
    Study(Adapter),
}

fn routes() -> impl Iterator<Item = Route> {
    [Route::Command, Route::Cut, Route::Delivery]
        .into_iter()
        .chain(ADAPTERS.map(Route::Study))
}

fn query(
    e: &mut Engine,
    reader: &Reader,
    fan: &Fan,
    route: Route,
    budget: usize,
) -> Result<Frontier, StoreError> {
    let target = fan.target;
    match route {
        Route::Command => crate::command::heads(e, target, PROPOSAL, budget),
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
    for route in routes() {
        for proposals in [true, false] {
            for i in 0..3 {
                let mut e = open(&format!("missing-{route:?}-{proposals}-{i}"), true);
                let fan = populate(&mut e, 3, 3, Absent);
                let ids = if proposals { &fan.proposals } else { &fan.main };
                let missing = *ids.iter().nth(i).unwrap();
                e.test_store().test_remove_replay_row(missing).unwrap();
                let rd = e.test_reader();
                let attempts = if proposals { i + 1 } else { 3 * i + 1 };
                let (result, counts) =
                    with_hook_counts(|| query(&mut e, &rd, &fan, route, attempts));
                assert!(
                    matches!(result, Err(StoreError::StoreCorrupt("reach_R_op"))),
                    "{result:?}"
                );
                // Each probe reads the MAIN row first and the proposal row second.
                assert_eq!(
                    counts.reach_rows,
                    (if proposals { 2 * i + 2 } else { 6 * i + 1 }) as u64
                );
                assert!(matches!(
                    rd.at_cut(|_| Ok(())),
                    Err(StoreError::StoreStopped)
                ));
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
        let (result, counts) = with_hook_counts(|| query(&mut e, &rd, &fan, route, 1));
        assert_eq!(result.unwrap(), fan.proposals);
        assert_eq!(counts.reach_rows, 2);
        drop(rd);
        e.close().unwrap();
    }
}

#[test]
fn admission_checks_change_which_error_is_seen() {
    // An intact R index is not a validity check for the independent ops table.
    // Pin the distinction so integration cannot silently replace the callback.
    for route in routes() {
        for (remove_q, remove_m_index) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let mut e = open(
                &format!("record-{route:?}-{remove_q}-{remove_m_index}"),
                true,
            );
            let fan = populate(&mut e, 1, 1, Absent);
            let q = *fan.proposals.iter().next().unwrap();
            let m = *fan.main.iter().next().unwrap();
            if remove_q {
                e.test_store().test_edit_raw_row("ops", &q.0, None).unwrap();
            }
            if remove_m_index {
                e.test_store().test_remove_replay_row(m).unwrap();
            }
            let rd = e.test_reader();
            let (answer, counts) = with_hook_counts(|| query(&mut e, &rd, &fan, route, 1));
            if remove_q && matches!(route, Route::Study(_)) {
                assert!(matches!(
                    answer,
                    Err(StoreError::StoreCorrupt("missing study head"))
                ));
                assert_eq!(counts.reach_rows, 0);
            } else if remove_m_index {
                assert!(matches!(
                    answer,
                    Err(StoreError::StoreCorrupt("reach_R_op"))
                ));
                assert_eq!(counts.reach_rows, 1);
            } else {
                assert_eq!(answer.unwrap(), Frontier::from([q, m]));
                assert_eq!(counts.reach_rows, 2);
            }
            drop(rd);
            e.close().unwrap();
        }
    }
}
