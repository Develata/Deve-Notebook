//! The Phase 1a main gate: the FugueMax reference interpreter (W1) and the
//! Eg-walker replay (W2), written independently, produce the same
//! `(CharId, value, author)` sequence on random multi-replica histories,
//! after every event and in several causal delivery orders.
//!
//! Added at integration by Claude (`docs/work/1a.md`). Neither writer saw
//! the other's code.
//!
//! # Undo (B3 U4, `docs/work/1b-b3.md`; spec `docs/work/1b-undo.md` U10)
//!
//! The second half runs the same gate on [`text_undo_history`] histories,
//! which add random `Undo` and `Revert` ops, and compares all three U9
//! outputs (`visible()`, `undone()`, `control()`) of `ReferenceText`,
//! `EgWalkerText::new()` and `EgWalkerText::without_optimizations()` after
//! every event, in `min(4, available)` distinct causal orders (creation
//! order, 3 random ones with repeats dropped, then the first missing
//! orders of `testkit::delivery_orders`; [`four_orders`]), and checks that
//! the final U9 output is the same in every order (U8). The generator's own
//! [`UndoTextModel`] is compared too, so a generator bug is told apart from
//! a replica bug. Since the B3 integration every test here runs on the
//! replicas; none is ignored.
//!
//! **Attribution** (U11): three authors, invariance under renaming authors,
//! and an undoer who is no author ([`attribution_three_authors`],
//! [`attribution_renaming`], [`attribution_independent_undoer`]), each on
//! the model and on every replica.
//!
//! # Random configuration
//!
//! Both proptests pin `cases = 384`, `RngAlgorithm::ChaCha` and a fixed
//! seed, and draw the replica and step counts as `u8` and `u32` (converted
//! to `usize` afterwards), so the cases do not depend on the width of
//! `usize`. The `proptest!` macro applies `PROPTEST_*` environment
//! variables on top of this configuration (`contextualize_config`), so the
//! acceptance run has none of them set. Failures persist to
//! `proptest-regressions/text_differential.txt` and
//! `proptest-regressions/text_differential_undo.txt`. The fixed-seed sweeps
//! use the testkit [`Rng`] only.
//!
//! # Mutation witnesses (U14, rules v1)
//!
//! Each mutant of the spec's U14 table must fail at least one test. The
//! fixture witnesses are in `tests/common/undo_fixtures.rs`, run by
//! `check_text_undo_fixtures` on both replicas and on the generators' model
//! (`tests/testkit.rs`). The "model run" column records mutants executed
//! against the model in scratch copies (not committed), with the first
//! fixture that failed: five on 2026-11-23 before E22 existed, and "control
//! ops coverable" again after E22 was added (2026-11-23). The last column
//! names a generated check whose asserted coverage contains the case;
//! "beyond the bound" means the case needs three control ops, which the
//! exhaustive bound (two) excludes.
//!
//! | Mutant | Fixture witness | Model run | Also reached by |
//! |---|---|---|---|
//! | `Revert` as intent-level redo | E9 | killed, E9 | beyond the bound |
//! | Coverage ignoring the replay past | E4 | killed, E4 | exhaustive flag "an op of the key concurrent with its Undo" |
//! | Intents ignoring the author | E5 | killed, E1 (and the V1 error fixtures) | exhaustive flag "same intent, another author" |
//! | Un-delete creating a new character | E1, exact `CharId` | n/a: the model cannot express it | exhaustive flag "an Undo covering a delete"; every check compares `CharId`s |
//! | Undoing an insert also hides characters inside it | E2 | n/a | exhaustive flag "an insert between two characters of another insert that is undone" |
//! | `P` and `E` sharing one undo state | E13 | n/a (no `P`) | exhaustive flag "an edit concurrent with a control op" |
//! | A retreated `Revert` re-enables its targets unconditionally | E15, position probe | n/a | beyond the bound (two `Revert`s of one target) |
//! | Rebuild from a visible-only base | E7 | n/a | U13 statistics (U2) |
//! | Horizon not applied to `Revert` | E16 (**rules v2 only**) | n/a | none: the v1 horizon is empty |
//! | One effective bit per control op instead of per pair | E17 (**rules v2 only**) | n/a | none: equivalent under an empty horizon |
//! | Batch `Revert` toggling targets one by one | E18 | killed, E15 (a toggling variant; pre-E22 run) | `multi_target_reverts` rate of the generator and the sweep (only shows several targets; E18, whose batch has mutually dependent targets, stays the concrete witness) |
//! | Lamport recomputed on the filtered tree DAG | tree vectors (U3) | n/a | not text |
//! | *(not in U14)* Control ops coverable by an `Undo` of their key | E22 (valid input, full U9 output), and the V1 fixture "control ops are not coverable" for validity | pre-E22: survived every fixture; after E22: killed, E22 | exhaustive flag "an Undo of the key of a control op in its past"; generated control ops share keys with primary ops |
//!
//! The exhaustive comparison of `tests/exhaustive.rs` was also run with the
//! correct model as the reference and a mutant model in place of both
//! Eg-walker modes (scratch, not committed, pre-E22). It killed "coverage
//! ignoring the replay past", "intents ignoring the author" (covering
//! only) and "control ops coverable", each on a 3-event history.
//!
//! The spec's U14 table (r5) marks both E16 and E17 as rules v2, as U12
//! does.

mod common;

use common::replay_past::{Applied, RefPast, asked_since, text_questions_listing};
use common::undo_fixtures::{insert, op, revert, undo};
use deve_crdt::testkit::{
    Rng, TextHistoryConfig, TextUndoConfig, UNDO_KEYS, UndoTextModel, delivery_orders,
    random_delivery_order, text_history, text_stats, text_undo_history, with_listed_covers,
};
use deve_crdt::text::{EgWalkerText, ReferenceText, TextReplica, VisibleChar};
use deve_crdt::{ControlState, UndoneOp};
use deve_model::{ActorId, IntentId, IntentKey, OpId, TextEvent, TextOp};
use proptest::prelude::*;
use proptest::test_runner::{Config, FileFailurePersistence, RngAlgorithm, RngSeed};
use std::collections::BTreeMap;

/// The generated history for one case: `testkit::text_history` with the
/// default shape (inserts of 1–3 characters from an alphabet with
/// multi-byte and combining characters, deletes of 1–3, 30 % merges, 30 %
/// deletes) and the given replica and step counts.
fn history(replicas: usize, steps: usize, seed: u64) -> Vec<TextEvent> {
    let cfg = TextHistoryConfig {
        replicas,
        steps,
        ..TextHistoryConfig::default()
    };
    text_history(&mut Rng::new(seed), &cfg)
}

/// Applies `order` to a fresh reference and a fresh Eg-walker replica (both
/// modes) and compares the full visible sequences after every event.
fn compare(events: &[TextEvent], order: &[usize]) {
    let mut reference = ReferenceText::default();
    let mut optimized = EgWalkerText::new();
    let mut plain = EgWalkerText::without_optimizations();
    for (step, &i) in order.iter().enumerate() {
        let e = &events[i];
        reference.apply(e).unwrap();
        optimized.apply(e).unwrap();
        plain.apply(e).unwrap();
        let want = reference.visible();
        assert_eq!(
            optimized.visible(),
            want,
            "optimized, order {order:?}, step {step}"
        );
        assert_eq!(
            plain.visible(),
            want,
            "unoptimized, order {order:?}, step {step}"
        );
    }
}

/// The pinned proptest configuration of the 1a gate (see "Random
/// configuration" in the module docs).
fn config() -> Config {
    Config {
        cases: 384,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(0x1a_d1ff_0001),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_differential.txt"
        )))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(config())]

    /// Proptest shrinks these parameters, not individual generation steps:
    /// a shrunk failure has fewer replicas or steps, or other seeds, and the
    /// generator rebuilds the whole history from them.
    #[test]
    fn reference_and_egwalker_agree(
        replicas in 2u8..=5,
        steps in 1u32..=40,
        seed in any::<u64>(),
        order_seed in any::<u64>(),
    ) {
        let (replicas, steps) = (usize::from(replicas), usize::try_from(steps).unwrap());
        let events = history(replicas, steps, seed);
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        let mut rng = Rng::new(order_seed);
        for _ in 0..3 {
            compare(&events, &random_delivery_order(&events, &mut rng));
        }
    }
}

/// The shared paper fixtures, through both implementations side by side.
#[test]
fn fixtures_agree() {
    for fixture in common::text_fixtures::text_fixtures() {
        let orders = common::order::delivery_orders(&fixture.events, 2_000);
        // A cyclic fixture would have no orders and pass with no comparison.
        assert!(!orders.is_empty(), "{}: no delivery order", fixture.name);
        for order in orders {
            compare(&fixture.events, &order);
        }
    }
}

/// The generator must produce what the gate is about: concurrent edits,
/// merges (events with several parents), deletes, multi-character and
/// non-ASCII inserts, and multi-head results. Builds 300 histories over a
/// fixed seed range, the same shapes as the proptest, checks the rates, and
/// runs the comparison on them too (creation order plus one random order).
#[test]
fn generator_covers_concurrency_merges_and_deletes() {
    let total = 300u64;
    let (mut merged, mut deleted, mut multi_char, mut non_ascii, mut multi_head) = (0, 0, 0, 0, 0);
    let mut orders = Rng::new(0x5eed_1a00_0000_0001);
    for seed in 0..total {
        let replicas = 2 + usize::try_from(seed % 4).unwrap();
        let steps = 1 + usize::try_from(seed * 7 % 40).unwrap();
        let events = history(replicas, steps, 0x1a_d1ff_0000 + seed);
        let stats = text_stats(&events);
        merged += u64::from(stats.merges > 0);
        deleted += u64::from(stats.deletes > 0);
        multi_char += u64::from(stats.multi_char_inserts > 0);
        non_ascii += u64::from(stats.non_ascii_inserts > 0);
        multi_head += u64::from(stats.heads > 1);
        let creation: Vec<usize> = (0..events.len()).collect();
        compare(&events, &creation);
        compare(&events, &random_delivery_order(&events, &mut orders));
    }
    eprintln!(
        "of {total} histories: merged {merged}, deleted {deleted}, multi-char {multi_char}, \
         non-ASCII {non_ascii}, multi-head {multi_head}"
    );
    assert!(merged * 2 >= total, "merges in {merged}/{total}");
    assert!(deleted * 2 >= total, "deletes in {deleted}/{total}");
    assert!(
        multi_char * 2 >= total,
        "multi-character inserts in {multi_char}/{total}"
    );
    assert!(
        non_ascii * 2 >= total,
        "non-ASCII inserts in {non_ascii}/{total}"
    );
    assert!(
        multi_head * 2 >= total,
        "multiple heads in {multi_head}/{total}"
    );
}

// ===========================================================================
// Undo: histories with control ops
// ===========================================================================

/// The U9 output of a replica.
type Output = (Vec<VisibleChar>, Vec<UndoneOp>, Vec<ControlState>);

fn output<R: TextReplica>(replica: &R) -> Output {
    (replica.visible(), replica.undone(), replica.control())
}

/// `testkit::text_undo_history` with the default rates (35 % of edits are
/// control ops when one is possible, half of those `Revert`s when a control
/// op is known, up to 3 targets, the U11 keys) and the given replica and
/// step counts.
fn undo_history(replicas: usize, steps: usize, seed: u64) -> Vec<TextEvent> {
    let cfg = TextUndoConfig {
        text: TextHistoryConfig {
            replicas,
            steps,
            ..TextHistoryConfig::default()
        },
        ..TextUndoConfig::default()
    };
    text_undo_history(&mut Rng::new(seed), &cfg)
}

/// Applies `order` to the reference, both Eg-walker modes and the
/// generator's model, compares all three U9 outputs after every event, and
/// returns the final one.
fn compare_undo(events: &[TextEvent], order: &[usize]) -> Output {
    let mut reference = ReferenceText::default();
    let mut optimized = EgWalkerText::new();
    let mut plain = EgWalkerText::without_optimizations();
    let mut model = UndoTextModel::default();
    for (step, &i) in order.iter().enumerate() {
        let e = &events[i];
        reference.apply(e).unwrap();
        optimized.apply(e).unwrap();
        plain.apply(e).unwrap();
        model.apply(e).unwrap();
        let want = output(&reference);
        assert_eq!(
            output(&optimized),
            want,
            "optimized, order {order:?}, step {step}"
        );
        assert_eq!(
            output(&plain),
            want,
            "unoptimized, order {order:?}, step {step}"
        );
        assert_eq!(
            output(&model),
            want,
            "the generator's model, order {order:?}, step {step}"
        );
    }
    output(&reference)
}

/// Up to 4 distinct causal orders of `events`: creation order, then three
/// random orders drawn from `order_seed` (always all three draws, so every
/// order checked before deduplication is still checked), keeping only new
/// ones, then the first orders of [`delivery_orders`] that are still
/// missing, until there are `min(4, number of causal orders)`. Returns the
/// orders and whether the random draws repeated an order that this fill
/// replaced.
fn four_orders(events: &[TextEvent], order_seed: u64) -> (Vec<Vec<usize>>, bool) {
    let mut orders: Vec<Vec<usize>> = vec![(0..events.len()).collect()];
    let mut rng = Rng::new(order_seed);
    for _ in 0..3 {
        let order = random_delivery_order(events, &mut rng);
        if !orders.contains(&order) {
            orders.push(order);
        }
    }
    let drawn = orders.len();
    // The first 4 orders of the depth-first enumeration are distinct, so
    // together with `orders` they hold min(4, available) distinct ones.
    let first = delivery_orders(events, 4);
    for order in &first {
        if orders.len() == 4 {
            break;
        }
        if !orders.contains(order) {
            orders.push(order.clone());
        }
    }
    assert_eq!(orders.len(), first.len().min(4), "distinct causal orders");
    let filled = orders.len() > drawn;
    (orders, filled)
}

/// U10 and U8: [`compare_undo`] in each order of [`four_orders`], and the
/// final U9 output equals that of creation order. Returns whether orders
/// were filled in.
fn compare_undo_in_4_orders(events: &[TextEvent], order_seed: u64) -> bool {
    let (orders, filled) = four_orders(events, order_seed);
    let want = compare_undo(events, &orders[0]);
    for order in &orders[1..] {
        assert_eq!(
            compare_undo(events, order),
            want,
            "final U9 output in order {order:?} differs from creation order"
        );
    }
    filled
}

/// The entries that are given the past agree with `apply` on `order` after
/// every event, ask what a kernel that lists covers of at most `limit` ops
/// has to ask, and walk nothing to judge. Returns the links that the passes
/// for stored covers followed.
fn compare_checked(events: &[TextEvent], order: &[usize], limit: usize) -> u64 {
    let mut past = RefPast::of_text(events);
    let (mut applied, mut kept) = (Applied::default(), Vec::new());
    let mut replicas = [(); 3].map(|()| EgWalkerText::new());
    let mut plain = EgWalkerText::without_optimizations();
    for &i in order {
        let e = &events[i];
        let want = text_questions_listing(limit, &applied, &kept, e);
        let [walked, checked, admitted] = &mut replicas;
        walked.apply(e).unwrap();
        let from = past.asked.len();
        checked.apply_checked(e, &mut past).unwrap().unwrap();
        assert_eq!(asked_since(&past, from), want, "{order:?}: {:?}", e.id);
        let from = past.asked.len();
        admitted.apply_admitted(e, &mut past).unwrap();
        assert_eq!(asked_since(&past, from), want, "{order:?}: {:?}", e.id);
        plain.apply_admitted(e, &mut past).unwrap();
        let steps = walked.replay_counters().stored_cover_steps;
        for r in [&*checked, &*admitted] {
            assert_eq!(output(r), output(walked), "{order:?}: {:?}", e.id);
            let counters = r.replay_counters();
            assert_eq!(counters.past_walk_steps.total(), 0, "{:?}", e.id);
            assert_eq!(counters.stored_cover_steps, steps, "{:?}", e.id);
        }
        assert_eq!(output(&plain), output(walked), "{order:?}: {:?}", e.id);
        let parents: Vec<OpId> = e.text_parents.iter().copied().collect();
        applied.push(e.id, &parents);
        kept.push(e.clone());
    }
    let steps = replicas[0].replay_counters().stored_cover_steps;
    for r in replicas.iter().chain([&plain]) {
        r.check_invariants().unwrap();
    }
    steps
}

/// Long covers (D114): with covers of at most 0 and 3 ops listed, every
/// entry gives the reference's output after every event of histories that
/// undo one or two intents again and again, in creation order and in random
/// ones.
#[test]
fn long_covers_agree() {
    const KEYS: [&[IntentKey]; 2] = [&[UNDO_KEYS[0]], &[UNDO_KEYS[0], UNDO_KEYS[2]]];
    for limit in [0, 3] {
        let mut passes = 0;
        with_listed_covers(limit, || {
            for seed in 0..24 {
                let cfg = TextUndoConfig {
                    text: TextHistoryConfig {
                        replicas: 2 + seed as usize % 3,
                        steps: 70,
                        ..TextHistoryConfig::default()
                    },
                    keys: KEYS[seed as usize % 2],
                    ..TextUndoConfig::default()
                };
                let events = text_undo_history(&mut Rng::new(0xd114_3000 + seed), &cfg);
                let random = random_delivery_order(&events, &mut Rng::new(seed + 1));
                let creation: Vec<usize> = (0..events.len()).collect();
                let want = compare_undo(&events, &creation);
                assert_eq!(compare_undo(&events, &random), want);
                for order in [creation, random] {
                    passes += compare_checked(&events, &order, limit);
                }
            }
        });
        assert!(passes > 0, "{limit}");
    }
}

/// Reverts of many controls at once, of reverts too, on branches and in random
/// orders: one cascade reaches a control through several of its listers. All
/// modes give the reference's output after every event.
#[test]
fn nested_batch_reverts_agree() {
    let mut repeats = 0;
    for seed in 0..48 {
        let cfg = TextUndoConfig {
            text: TextHistoryConfig {
                replicas: 2 + seed as usize % 3,
                steps: 60,
                ..TextHistoryConfig::default()
            },
            control_percent: 65,
            revert_percent: 70,
            max_revert_targets: 6,
            ..TextUndoConfig::default()
        };
        let events = text_undo_history(&mut Rng::new(0xd114_5000 + seed), &cfg);
        let lists: BTreeMap<OpId, &[OpId]> = events
            .iter()
            .filter_map(|e| match &e.op {
                TextOp::Revert { targets } => Some((e.id, targets.as_slice())),
                _ => None,
            })
            .collect();
        // Reverts whose list, or the lists in it, name a control twice.
        repeats += lists
            .values()
            .filter(|list| {
                let below = list.iter().filter_map(|t| lists.get(t)).copied().flatten();
                let mut named: Vec<OpId> = list.iter().chain(below).copied().collect();
                named.sort_unstable();
                named.windows(2).any(|w| w[0] == w[1])
            })
            .count();
        let random = random_delivery_order(&events, &mut Rng::new(seed + 1));
        let creation: Vec<usize> = (0..events.len()).collect();
        let want = compare_undo(&events, &creation);
        assert_eq!(compare_undo(&events, &random), want);
        for order in [creation, random] {
            compare_checked(&events, &order, 64);
        }
    }
    assert!(repeats > 100, "{repeats}");
}

/// The sequence that needs every part of D114 at once: an undo of 65
/// inserts, cancelled, in force again and cancelled again, and a concurrent
/// insert of the same intent that arrives at every place. If that is before
/// the last covered insert, the undo is known by its ends alone and its
/// cover takes a pass; later ones come after the cover. Of 64 inserts the
/// undo keeps a list. The numbers are those of D114, not the constant's.
#[test]
fn a_late_insert_then_cancelled_and_in_force_again() {
    for inserts in [64, 65] {
        let undoes = inserts + 1;
        let chain = (1..=inserts).map(|i| {
            let parents: Vec<u64> = (i > 1).then(|| i - 1).into_iter().collect();
            insert(i, 1, 7, &parents, 0, "x")
        });
        let mut line: Vec<TextEvent> = chain.collect();
        line.push(undo(undoes, 2, 50, &[inserts], 1, 7));
        for i in 1..=3 {
            let last = undoes + i - 1;
            line.push(revert(undoes + i, 2, 50 + i, &[last], &[last]));
        }
        // Beside the second insert.
        let late = insert(90, 1, 7, &[1], 1, "late");
        for place in [
            1,
            2,
            inserts - 1,
            inserts,
            inserts + 1,
            inserts + 2,
            inserts + 4,
        ] {
            let mut events = line.clone();
            events.insert(place as usize, late.clone());
            let order: Vec<usize> = (0..events.len()).collect();
            let (visible, undone, _) = compare_undo(&events, &order);
            assert!(undone.is_empty());
            assert_eq!(visible.len() as u64, inserts + 4);
            let passes = compare_checked(&events, &order, 64);
            let needed = inserts == 65 && place < inserts;
            assert_eq!(
                passes > 0,
                needed,
                "{inserts} inserts, at {place}: {passes}"
            );
            // In force: all but the late one are undone.
            let in_force = &events[..events.len() - 1];
            let mut text = EgWalkerText::new();
            in_force.iter().for_each(|e| text.apply(e).unwrap());
            if place < inserts + 4 {
                assert_eq!(text.visible().len(), 4);
                assert!(text.undone().iter().all(|u| u.op != op(90)));
            }
        }
    }
}

/// The pinned proptest configuration of the undo gate (see "Random
/// configuration" in the module docs).
fn undo_config() -> Config {
    Config {
        cases: 384,
        rng_algorithm: RngAlgorithm::ChaCha,
        rng_seed: RngSeed::Fixed(0x1b_b3d1_ff01),
        failure_persistence: Some(Box::new(FileFailurePersistence::Direct(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/proptest-regressions/text_differential_undo.txt"
        )))),
        ..Config::default()
    }
}

proptest! {
    #![proptest_config(undo_config())]

    /// U10: the replicas agree on random histories with control ops.
    #[test]
    fn reference_and_egwalker_agree_with_control_ops(
        replicas in 2u8..=5,
        steps in 1u32..=40,
        seed in any::<u64>(),
        order_seed in any::<u64>(),
    ) {
        let (replicas, steps) = (usize::from(replicas), usize::try_from(steps).unwrap());
        compare_undo_in_4_orders(&undo_history(replicas, steps, seed), order_seed);
    }
}

/// The fixed-seed sweep: 300 histories, 2–5 replicas, 1–40 steps.
fn undo_sweep() -> impl Iterator<Item = (u64, Vec<TextEvent>)> {
    (0..300u64).map(|seed| {
        let replicas = 2 + usize::try_from(seed % 4).unwrap();
        let steps = 1 + usize::try_from(seed * 7 % 40).unwrap();
        (seed, undo_history(replicas, steps, 0x1b_b3d1_ff00 + seed))
    })
}

/// What the sweep exercises: each kind of control-op case in at least the
/// stated share of its histories. Generation only: it checks the inputs
/// that [`undo_sweep_agrees`] runs, without any replica.
#[test]
fn undo_sweep_covers_control_ops() {
    let total = 300u64;
    let mut have = [0u64; 7];
    for (_, events) in undo_sweep() {
        let s = text_stats(&events);
        for (n, hit) in have.iter_mut().zip([
            s.undos > 0,
            s.reverts > 0,
            s.reverts_of_reverts > 0,
            s.multi_target_reverts > 0,
            s.branched_undos > 0,
            s.delete_undos > 0,
            s.edits_after_control > 0,
        ]) {
            *n += u64::from(hit);
        }
    }
    let rules = [
        ("undos", 2),
        ("reverts", 2),
        ("reverts of reverts", 6),
        ("multi-target reverts", 4),
        ("undos of an intent with ops in several branches", 5),
        ("undos covering a delete", 3),
        ("edits after a control op", 2),
    ];
    for ((name, _), n) in rules.iter().zip(have) {
        eprintln!("undo sweep: {name} in {n} of {total} histories");
    }
    for ((name, share), n) in rules.iter().zip(have) {
        assert!(
            n * share >= total,
            "{name} in only {n} of {total} histories (want 1/{share})"
        );
    }
}

/// U10 and U8 on the fixed-seed sweep, in `min(4, available)` distinct
/// causal orders per history. Before the orders were deduplicated
/// (2026-11-23), the random draws repeated an order in 16 histories with
/// control ops where more orders existed, 14 of them with at least 4
/// orders (U4 review), and in 4 histories without control ops: 20 of the
/// 300, which [`four_orders`] now fills in.
#[test]
fn undo_sweep_agrees() {
    let mut filled = 0u64;
    for (seed, events) in undo_sweep() {
        filled += u64::from(compare_undo_in_4_orders(
            &events,
            0x5eed_1b00_0000_0000 + seed,
        ));
    }
    eprintln!("undo sweep: orders filled in for {filled} of 300 histories");
}

// ---------------------------------------------------------------------------
// Attribution (U11)
// ---------------------------------------------------------------------------

/// Keys over three authors: `A` with two intents, `B`, and `C`.
const THREE_AUTHOR_KEYS: [IntentKey; 4] = [
    UNDO_KEYS[0],
    UNDO_KEYS[1],
    UNDO_KEYS[2],
    IntentKey {
        author: ActorId::from_u64(3),
        intent: IntentId::from_u64(0),
    },
];

/// The undoer of [`attribution_independent_undoer`]: no key's author.
const UNDOER: ActorId = ActorId::from_u64(4);

/// Seeds of the attribution checks.
const ATTRIBUTION_SEEDS: u64 = 120;

fn attribution_history(
    seed: u64,
    keys: &'static [IntentKey],
    undoer: Option<ActorId>,
) -> Vec<TextEvent> {
    let cfg = TextUndoConfig {
        text: TextHistoryConfig {
            replicas: 2 + usize::try_from(seed % 3).unwrap(),
            steps: 10 + usize::try_from(seed % 21).unwrap(),
            ..TextHistoryConfig::default()
        },
        keys,
        undoer,
        ..TextUndoConfig::default()
    };
    text_undo_history(&mut Rng::new(0xa77_0000 + seed), &cfg)
}

/// The U9 output after every event of `order`, from a replica made by
/// `fresh`.
fn outputs<R: TextReplica>(fresh: fn() -> R, events: &[TextEvent], order: &[usize]) -> Vec<Output> {
    let mut replica = fresh();
    order
        .iter()
        .map(|&i| {
            replica.apply(&events[i]).unwrap();
            output(&replica)
        })
        .collect()
}

fn key_of(e: &TextEvent) -> IntentKey {
    IntentKey {
        author: e.author,
        intent: e.intent,
    }
}

/// Three authors: after every event, each visible character carries the
/// author of its insert (also when an undo or a revert brought it back),
/// each control op the author of the control op, and each undone op is
/// covered only by `Undo`s of its own key. Some history shows text of all
/// three authors, and each author's ops are undone somewhere.
fn attribution_three_authors<R: TextReplica>(fresh: fn() -> R) {
    let mut three_visible = 0u64;
    let mut undone_authors = std::collections::BTreeSet::new();
    for seed in 0..ATTRIBUTION_SEEDS {
        let events = attribution_history(seed, &THREE_AUTHOR_KEYS, None);
        let by_id: BTreeMap<OpId, &TextEvent> = events.iter().map(|e| (e.id, e)).collect();
        let order = random_delivery_order(&events, &mut Rng::new(seed));
        for (visible, undone, control) in outputs(fresh, &events, &order) {
            for c in &visible {
                assert_eq!(c.author, by_id[&c.id.op].author, "seed {seed}: {c:?}");
            }
            let authors: std::collections::BTreeSet<ActorId> =
                visible.iter().map(|c| c.author).collect();
            three_visible += u64::from(authors.len() == 3);
            for u in &undone {
                undone_authors.insert(by_id[&u.op].author);
                for by in &u.covered_by {
                    let TextOp::Undo { target } = by_id[by].op else {
                        panic!("seed {seed}: {by:?} is not an Undo");
                    };
                    assert_eq!(target, key_of(by_id[&u.op]), "seed {seed}");
                }
            }
            for c in &control {
                assert_eq!(c.author, by_id[&c.id].author, "seed {seed}");
            }
        }
    }
    assert!(three_visible > 0, "no version shows text of three authors");
    assert_eq!(undone_authors.len(), 3, "undone authors {undone_authors:?}");
}

/// Renames every author of `events`, the targets of `Undo`s included.
fn rename(events: &[TextEvent], f: impl Fn(ActorId) -> ActorId) -> Vec<TextEvent> {
    events
        .iter()
        .map(|e| {
            let mut e = e.clone();
            e.author = f(e.author);
            if let TextOp::Undo { target } = &mut e.op {
                target.author = f(target.author);
            }
            e
        })
        .collect()
}

/// Renaming authors (a cyclic permutation of the three, and a map of `A`
/// onto a fresh actor) renames the authors in the output and changes
/// nothing else, after every event.
fn attribution_renaming<R: TextReplica>(fresh: fn() -> R) {
    let renamings: [fn(ActorId) -> ActorId; 2] = [
        |a| match a {
            a if a == ActorId::from_u64(1) => ActorId::from_u64(2),
            a if a == ActorId::from_u64(2) => ActorId::from_u64(3),
            a if a == ActorId::from_u64(3) => ActorId::from_u64(1),
            a => a,
        },
        |a| match a {
            a if a == ActorId::from_u64(1) => ActorId::from_u64(0xa11ce),
            a => a,
        },
    ];
    for seed in 0..ATTRIBUTION_SEEDS {
        let events = attribution_history(seed, &THREE_AUTHOR_KEYS, None);
        let order = random_delivery_order(&events, &mut Rng::new(seed));
        let before = outputs(fresh, &events, &order);
        for f in renamings {
            let after = outputs(fresh, &rename(&events, f), &order);
            let renamed: Vec<Output> = before
                .iter()
                .map(|(visible, undone, control)| {
                    let visible = visible
                        .iter()
                        .map(|c| VisibleChar {
                            author: f(c.author),
                            ..*c
                        })
                        .collect();
                    let control = control
                        .iter()
                        .map(|c| ControlState {
                            author: f(c.author),
                            ..c.clone()
                        })
                        .collect();
                    (visible, undone.clone(), control)
                })
                .collect();
            assert_eq!(after, renamed, "seed {seed}");
        }
    }
}

/// An undoer who is no author: every control op is attributed to it, and
/// the history behaves exactly as the one whose control ops have the
/// authors and intents derived from their IDs (control ops are not
/// coverable, and the undoer never orders anything): the same `visible()`
/// (authors included) and `undone()`, and the same `control()` up to the
/// control ops' authors.
fn attribution_independent_undoer<R: TextReplica>(fresh: fn() -> R) {
    let mut undone_somewhere = false;
    for seed in 0..ATTRIBUTION_SEEDS {
        let events = attribution_history(seed, &UNDO_KEYS, Some(UNDOER));
        let derived: Vec<TextEvent> = events
            .iter()
            .map(|e| {
                let mut e = e.clone();
                if matches!(e.op, TextOp::Undo { .. } | TextOp::Revert { .. }) {
                    let n = u64::from_be_bytes(e.id.0[24..].try_into().unwrap());
                    let key = UNDO_KEYS[usize::try_from(n % 3).unwrap()];
                    (e.author, e.intent) = (key.author, key.intent);
                }
                e
            })
            .collect();
        let order = random_delivery_order(&events, &mut Rng::new(seed));
        let with_undoer = outputs(fresh, &events, &order);
        let without = outputs(fresh, &derived, &order);
        for ((v1, u1, c1), (v2, u2, c2)) in with_undoer.iter().zip(&without) {
            assert_eq!((v1, u1), (v2, u2), "seed {seed}");
            assert_eq!(c1.len(), c2.len());
            for (a, b) in c1.iter().zip(c2) {
                assert_eq!(a.author, UNDOER, "seed {seed}");
                assert_eq!((a.id, &a.effective_on), (b.id, &b.effective_on));
            }
            undone_somewhere |= !u1.is_empty();
        }
    }
    assert!(undone_somewhere, "no history undoes anything");
}

#[test]
fn attribution_three_authors_on_the_model() {
    attribution_three_authors(UndoTextModel::default);
}

#[test]
fn attribution_renaming_on_the_model() {
    attribution_renaming(UndoTextModel::default);
}

#[test]
fn attribution_independent_undoer_on_the_model() {
    attribution_independent_undoer(UndoTextModel::default);
}

#[test]
fn attribution_on_the_replicas() {
    attribution_three_authors(ReferenceText::default);
    attribution_three_authors(EgWalkerText::new);
    attribution_three_authors(EgWalkerText::without_optimizations);
    attribution_renaming(ReferenceText::default);
    attribution_renaming(EgWalkerText::new);
    attribution_renaming(EgWalkerText::without_optimizations);
    attribution_independent_undoer(ReferenceText::default);
    attribution_independent_undoer(EgWalkerText::new);
    attribution_independent_undoer(EgWalkerText::without_optimizations);
}
