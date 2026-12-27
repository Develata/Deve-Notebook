//! Fixed-seed descendants of store_cases' and settlement/random's proptests.

use super::cases::{Frames, Step, Work, request, scenario};
use super::oracle;
use super::protocol::Process;
use super::tests::copy_store;
use crate::common::fixtures::FIXTURES;
use crate::harness::{Rng, forged, frame, frame_with, insert, text_op};
use crate::persistent::Directory;
use crate::support::World;
use proptest::prelude::*;
use proptest::strategy::ValueTree;
use proptest::test_runner::{RngSeed, TestRunner};
use std::time::Duration;

const DELIVERY_SEED: u64 = 0x5032_a001;
const MIXED_SEED: u64 = 0x5032_e001;
const KILLS: u64 = 64;

pub fn steps(name: &str, seed: &str, world: &World) -> (Vec<Step>, Frames) {
    let mut runner = TestRunner::new(ProptestConfig {
        rng_seed: RngSeed::Fixed(seed.parse().unwrap()),
        failure_persistence: None,
        ..ProptestConfig::default()
    });
    let mut steps = Vec::new();
    let mut dependencies: Frames = FIXTURES
        .iter()
        .map(|row| frame(world.get(row.id)))
        .collect();
    let at = |work, time| Step { work, time };
    let reopen = |steps: &mut Vec<Step>, limits| steps.push(at(Work::Open(limits), None));
    if name == "random-delivery" {
        let mut rng = Rng::new(seed.parse().unwrap());
        let mut offers = vec![frame(world.get("rv1")), frame(world.get("g1"))];
        for _ in 0..1 + rng.below(8) {
            offers.push(dependencies[rng.below(dependencies.len())].clone());
        }
        rng.shuffle(&mut offers);
        let cap = deve_ledger::store::Pending {
            rows: rng.below(5) as u64,
            bytes: rng.below(1500) as u64,
        };
        let groups = prop::collection::vec(
            (
                prop::collection::vec(0usize..FIXTURES.len(), 1..8),
                any::<bool>(),
            ),
            1..20,
        )
        .new_tree(&mut runner)
        .unwrap()
        .current();
        steps.push(at(Work::Batch(vec![frame(world.get("t0"))]), None));
        steps.push(at(Work::Peer(offers, cap), Some(99)));
        reopen(&mut steps, Default::default());
        steps.push(at(
            Work::Batch(["c0", "g1"].map(|id| frame(world.get(id))).into()),
            Some(100),
        ));
        for (i, (indices, repeat)) in groups.into_iter().enumerate() {
            reopen(&mut steps, Default::default());
            let frames: Frames = indices.iter().map(|&j| dependencies[j].clone()).collect();
            if repeat {
                steps.push(at(Work::Batch(frames.clone()), None));
                steps.push(at(
                    Work::Batch(vec![frames[0].clone()]),
                    Some(101 + i as u64),
                ));
            } else {
                steps.push(at(Work::Batch(frames), Some(101 + i as u64)));
            }
        }
    } else {
        let g = world.get("g1");
        let mut bad_rules = g.body.clone();
        bad_rules[..2].fill(0);
        let mut bad_body = g.body.clone();
        bad_body.push(0xff);
        let mut pool: Frames = ["g1", "c0", "t0", "x8", "x8d", "m1", "g2", "rv1", "tm", "k1"]
            .map(|id| frame(world.get(id)))
            .into();
        pool.extend([
            frame_with(g, &forged(g)),
            vec![0],
            deve_ledger::encode_frame(&bad_rules, &g.signature),
            deve_ledger::encode_frame(&bad_body, &g.signature),
            frame(&text_op(
                world,
                "c0",
                insert(0, "abcdefghi"),
                &[],
                &[world.id("c0")],
                1900,
            )),
            frame(&text_op(
                world,
                "c0",
                insert(0, "P"),
                &[world.id("t0")],
                &[],
                1901,
            )),
            frame(&text_op(
                world,
                "c0",
                insert(0, "Q"),
                &[world.id("t0")],
                &[],
                1902,
            )),
            frame(&text_op(
                world,
                "c0",
                insert(100, "R"),
                &[],
                &[world.id("c0")],
                1903,
            )),
        ]);
        dependencies.extend(pool.iter().skip(14).cloned());
        let reject = Work::Request(request(7), vec![pool[8].clone(), vec![0]]);
        steps.push(at(reject.clone(), Some(100)));
        steps.push(at(
            Work::Request(request(8), vec![pool[15].clone(), pool[15].clone()]),
            None,
        ));
        steps.push(at(reject, None));
        let groups = prop::collection::vec(
            (
                0u8..10,
                0u8..2,
                0u64..5,
                prop::collection::vec(0usize..pool.len(), 1..8),
            ),
            8..22,
        )
        .new_tree(&mut runner)
        .unwrap()
        .current();
        for (i, (kind, author, number, indices)) in groups.into_iter().enumerate() {
            reopen(&mut steps, deve_ledger::store::Limits::uniform(6));
            let mut frames: Frames = indices.iter().map(|&j| pool[j].clone()).collect();
            let mut request_key = request(number);
            if author == 1 {
                request_key.creating_key = crate::support::key("D2");
            }
            let work = match kind {
                0 => Work::Rebuild,
                1 => {
                    frames.truncate(1);
                    Work::Batch(frames)
                }
                2 | 3 => Work::Batch(frames),
                4 => Work::OtherRepository(request_key, frames),
                _ => Work::Request(request_key, frames),
            };
            let time = (!matches!(work, Work::Rebuild) && i % 2 == 0).then_some(101 + i as u64);
            steps.push(at(work, time));
        }
    }
    (steps, dependencies)
}

fn run(name: &str, base: u64, start: u64) {
    for i in start..start + KILLS {
        let seed = base + i;
        let input = seed.to_string();
        let fixture = scenario(name, &input);
        let baseline = Directory::new();
        oracle::prepare(&fixture, &baseline.0);
        let trial = copy_store(&baseline.0);
        let mut rng = Rng::new(seed ^ 0x4352_4153_4800);
        let traced = copy_store(&baseline.0);
        let mut trace = Process::start(name, &input, &traced.0, "*", false);
        trace.wait_clean();
        let armed = i % 2 == 0;
        let barriers: Vec<_> = trace
            .progress
            .barriers
            .iter()
            .filter(|barrier| barrier.transaction.is_some())
            .collect();
        let selected = barriers[rng.below(barriers.len())];
        let tx = 1 + rng.below(trace.progress.n as usize) as u64;
        let delay = Duration::from_micros(25 + rng.below(10_000) as u64);
        let plan = if armed { selected.name.as_str() } else { "-" };
        eprintln!("{name} seed={seed:#x} plan={plan} transaction={tx} delay={delay:?}");
        let mut child = Process::start(name, &input, &trial.0, plan, false);
        let cut = if armed {
            child.stop_at(&format!("barrier {}", selected.name));
            let reached = child.progress.barriers.last().unwrap();
            assert_eq!(reached, selected, "seed={seed:#x}");
            reached.cut
        } else {
            child.delay_after_begin(tx, delay)
        };
        let signal = child.kill();
        eprintln!(
            "{name} seed={seed:#x} last={:?} cut={cut:?} signal={signal} prefix={:?} inflight={:?}",
            child.progress.last, child.progress.committed, child.progress.inflight
        );
        oracle::verify_prefix(&fixture, &trial.0, &child.progress, cut);
    }
}

#[test]
fn crash_random_delivery() {
    run("random-delivery", DELIVERY_SEED, 0);
}

#[test]
#[ignore = "additional fixed crash seeds"]
fn crash_random_delivery_extra() {
    run("random-delivery", DELIVERY_SEED, KILLS);
}

#[test]
fn crash_random_mixed() {
    run("random-mixed", MIXED_SEED, 0);
}

#[test]
#[ignore = "additional fixed crash seeds"]
fn crash_random_mixed_extra() {
    run("random-mixed", MIXED_SEED, KILLS);
}
