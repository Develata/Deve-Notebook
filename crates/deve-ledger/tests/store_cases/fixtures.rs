//! The frozen fixture orders and signature copies used by ledger_fixtures.

use crate::common::fixtures::FIXTURES;
use crate::harness::{Rng, forged, frame, frame_with, second};
use crate::support::World;

#[derive(Clone, Copy, Eq, PartialEq)]
enum Copy {
    First,
    Genuine,
    Second,
    Bad,
}

fn check(world: &World, stream: impl IntoIterator<Item = (usize, Copy)>) {
    let mut pair = super::paired();
    for (index, copy) in stream {
        let name = FIXTURES[index].id;
        let signed = world.get(name);
        let frame = match copy {
            Copy::First | Copy::Genuine => frame(signed),
            Copy::Second => frame_with(signed, &second(world, name)),
            Copy::Bad => frame_with(signed, &forged(signed)),
        };
        pair.deliver(&frame);
    }
    pair.compare_derived();
}

#[test]
fn fixture_table_order() {
    check(
        &World::build(),
        (0..FIXTURES.len()).map(|i| (i, Copy::Genuine)),
    );
}

#[test]
fn fixture_reverse_order() {
    check(
        &World::build(),
        (0..FIXTURES.len()).rev().map(|i| (i, Copy::Genuine)),
    );
}

fn randomized_orders(shard: u64) {
    let world = World::build();
    let seeds = if super::super::REDUCED_CASES { 8 } else { 64 };
    for seed in (shard..seeds).step_by(8) {
        let mut rng = Rng::new(0x0b5_1300 + seed);
        let mut order: Vec<_> = (0..FIXTURES.len()).collect();
        rng.shuffle(&mut order);
        let mut stream: Vec<_> = order.into_iter().map(|i| (i, Copy::Genuine)).collect();
        for i in 0..FIXTURES.len() {
            let genuine = |s: &[(usize, Copy)]| {
                s.iter()
                    .position(|&pair| pair == (i, Copy::Genuine))
                    .unwrap()
            };
            if rng.below(3) == 0 {
                let p = rng.below(genuine(&stream) + 1);
                stream.insert(p, (i, Copy::Bad));
            }
            if rng.below(2) == 0 {
                let g = genuine(&stream);
                let p = g + 1 + rng.below(stream.len() - g);
                let copy = [Copy::First, Copy::Second, Copy::Bad][rng.below(3)];
                stream.insert(p, (i, copy));
            }
        }
        stream.extend(
            (0..FIXTURES.len())
                .flat_map(|i| [Copy::First, Copy::Second, Copy::Bad].map(|c| (i, c))),
        );
        check(&world, stream);
    }
}

macro_rules! fixture_shards {
    ($($case:ident = $i:literal),* $(,)?) => {$(
        #[test]
        fn $case() { randomized_orders($i); }
    )*};
}

fixture_shards! {
    fixture_random_0 = 0, fixture_random_1 = 1, fixture_random_2 = 2, fixture_random_3 = 3,
    fixture_random_4 = 4, fixture_random_5 = 5, fixture_random_6 = 6, fixture_random_7 = 7,
}
