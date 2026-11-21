//! Test and benchmark support (work item W4, `docs/work/1a.md`), behind the
//! `testkit` feature: deterministic random histories, causal delivery
//! orders and history statistics.
//!
//! Not part of the replication API. It is a library module rather than a
//! test helper so that integration tests, the Loro comparison
//! (`tools/loro-diff`) and the Phase 1b benchmark entry can share one
//! generator. Everything here is deterministic: the same seed gives the
//! same history on every platform.

use crate::Event;
use deve_model::{TextEvent, TreeEvent};

/// A small deterministic random number generator (xorshift64*), so that
/// histories do not depend on an external RNG crate or on the platform.
#[derive(Clone, Debug)]
pub struct Rng(u64);

impl Rng {
    /// A generator seeded with `seed` (a zero seed is replaced, since
    /// xorshift has a fixed point at zero).
    pub fn new(seed: u64) -> Self {
        Self(if seed == 0 {
            0x9E37_79B9_7F4A_7C15
        } else {
            seed
        })
    }

    /// The next 64 random bits.
    pub fn next_u64(&mut self) -> u64 {
        // xorshift64* (Vigna 2016): the state never becomes zero.
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    /// A uniform value in `0..n`. Panics if `n == 0`.
    pub fn below(&mut self, n: u64) -> u64 {
        assert!(n > 0, "Rng::below(0)");
        // The modulo bias is irrelevant for test generation.
        self.next_u64() % n
    }
}

/// Shape of a random text history.
#[derive(Clone, Debug)]
pub struct TextHistoryConfig {
    /// Number of replicas (actors), at least 1.
    pub replicas: usize,
    /// Number of generation steps (edits and merges).
    pub steps: usize,
    /// Longest insert, in characters (at least 1).
    pub max_insert: usize,
    /// Longest delete, in characters (at least 1).
    pub max_delete: usize,
    /// Percent of steps that merge another replica's events.
    pub merge_percent: u8,
    /// Percent of edit steps that delete (when the text is non-empty).
    pub delete_percent: u8,
    /// Characters inserts draw from.
    pub alphabet: &'static [char],
}

impl Default for TextHistoryConfig {
    fn default() -> Self {
        Self {
            replicas: 3,
            steps: 30,
            max_insert: 3,
            max_delete: 3,
            merge_percent: 30,
            delete_percent: 30,
            alphabet: &['a', 'b', 'c', 'é', '中', '😀', '\u{301}', ' '],
        }
    }
}

/// A random, valid text history: every edit is made by one replica against
/// its own current version, so its `text_parents` are that replica's heads
/// and its positions are in range there. Op IDs are unrelated to creation
/// order. Returns the events in creation order, which is a causal order.
pub fn text_history(rng: &mut Rng, cfg: &TextHistoryConfig) -> Vec<TextEvent> {
    let _ = (rng, cfg);
    todo!("W4")
}

/// Shape of a random file-tree history.
#[derive(Clone, Debug)]
pub struct TreeHistoryConfig {
    /// Number of replicas (actors), at least 1.
    pub replicas: usize,
    /// Number of generation steps (moves and merges).
    pub steps: usize,
    /// Size of the node pool moves draw from.
    pub nodes: usize,
    /// Percent of steps that merge another replica's events.
    pub merge_percent: u8,
    /// Percent of moves that go to `TRASH`.
    pub trash_percent: u8,
}

impl Default for TreeHistoryConfig {
    fn default() -> Self {
        Self {
            replicas: 3,
            steps: 30,
            nodes: 7,
            merge_percent: 30,
            trash_percent: 10,
        }
    }
}

/// A random, valid tree history, in creation order (a causal order).
pub fn tree_history(rng: &mut Rng, cfg: &TreeHistoryConfig) -> Vec<TreeEvent> {
    let _ = (rng, cfg);
    todo!("W4")
}

/// Every causal delivery order of `events` (index sequences), up to
/// `limit`. Parents outside the set are ignored.
pub fn delivery_orders<E: Event>(events: &[E], limit: usize) -> Vec<Vec<usize>> {
    let _ = (events, limit);
    todo!("W4")
}

/// One random causal delivery order of `events`.
pub fn random_delivery_order<E: Event>(events: &[E], rng: &mut Rng) -> Vec<usize> {
    let _ = (events, rng);
    todo!("W4")
}

/// What a text history exercises, for coverage assertions.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug)]
pub struct TextHistoryStats {
    /// Events.
    pub events: usize,
    /// Insert events.
    pub inserts: usize,
    /// Delete events.
    pub deletes: usize,
    /// Events with more than one parent.
    pub merges: usize,
    /// Heads of the whole history.
    pub heads: usize,
}

/// Counts what `events` exercise.
pub fn text_stats(events: &[TextEvent]) -> TextHistoryStats {
    let _ = events;
    todo!("W4")
}
